//! The due queue state machine: daily limits, sibling burying and gather.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::HashSet;

use ranki_model::Card;
use ranki_model::DEFAULT_DECK_ID;
use ranki_model::DeckKind;
use ranki_model::DeckPreset;
use ranki_model::DeckStats;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;

use super::config::queue_config;
use super::order::deck_rank_sql;
use super::order::merge;
use super::order::review_order_sql;
use super::position::unbury_if_day_rolled_over;
use crate::backend;
use crate::decks::RawCounts;
use crate::decks::add_deck_stats;
use crate::fnv_hash;
use crate::home_deck;
use crate::records::CARD_COLUMNS;
use crate::records::card_from_row;

fn card_columns_c() -> String {
    CARD_COLUMNS
        .split(", ")
        .map(|column| format!("c.{column}"))
        .collect::<Vec<_>>()
        .join(", ")
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LimitKind {
    New,
    Review,
}

#[derive(Clone, Copy)]
pub(super) struct Remaining {
    pub(super) new: u32,
    pub(super) review: u32,
}

impl Remaining {
    const fn get(self, kind: LimitKind) -> u32 {
        match kind {
            LimitKind::New => self.new,
            LimitKind::Review => self.review,
        }
    }

    const fn set(&mut self, kind: LimitKind, value: u32) {
        match kind {
            LimitKind::New => self.new = value,
            LimitKind::Review => self.review = value,
        }
    }
}

pub(super) struct Limits {
    pub(super) remaining: HashMap<Id, Remaining>,
    parents: HashMap<Id, Id>,
    children: HashMap<Id, Vec<Id>>,
    cap_new_to_review: bool,
    preset_of_deck: HashMap<Id, Id>,
    new_guarantees: HashMap<Id, u32>,
}

impl Limits {
    #[expect(
        clippy::too_many_arguments,
        reason = "limit construction needs decks, presets and today's state"
    )]
    pub(super) fn build(
        lookup: &DeckLookup<'_>,
        active: &[Id],
        today: u32,
        new_cards_ignore_review_limit: bool,
    ) -> Self {
        let mut parents = HashMap::with_capacity(lookup.decks.len());
        for deck in lookup.decks {
            if let Some((parent, _)) = deck.name.rsplit_once("::")
                && let Some(id) = lookup.by_name.get(parent).copied()
            {
                let _ = parents.insert(deck.id, id);
            }
        }
        let mut children: HashMap<Id, Vec<Id>> = HashMap::new();
        for deck in lookup.decks {
            if let Some(parent) = parents.get(&deck.id) {
                children.entry(*parent).or_default().push(deck.id);
            }
        }
        let mut remaining = HashMap::with_capacity(active.len());
        for id in active {
            let Some(deck) = lookup.by_id.get(id) else {
                continue;
            };
            let preset = lookup.presets.get(&deck.preset_id).copied();
            let new_per_day = preset.map_or_else(
                || DeckPreset::default().new_per_day,
                |entry| entry.new_per_day,
            );
            let reviews_per_day = preset.map_or_else(
                || DeckPreset::default().reviews_per_day,
                |entry| entry.reviews_per_day,
            );
            let new_day = current_limit(&deck.overrides.new_today, today)
                .unwrap_or_else(|| {
                    deck.overrides.new_limit.unwrap_or(new_per_day)
                });
            let review_day = current_limit(&deck.overrides.review_today, today)
                .unwrap_or_else(|| {
                    deck.overrides.review_limit.unwrap_or(reviews_per_day)
                });
            let studied_today = deck.common.last_day_studied == today;
            let new_done = if studied_today {
                u32::try_from(deck.common.new_studied).unwrap_or(0)
            } else {
                0
            };
            let review_done = if studied_today {
                u32::try_from(deck.common.review_studied).unwrap_or(0)
            } else {
                0
            };
            let mut review = review_day.saturating_sub(review_done);
            let mut new = new_day.saturating_sub(new_done);
            if !new_cards_ignore_review_limit {
                review = review.saturating_sub(new_done);
                new = new.min(review);
            }
            let _ = remaining.insert(deck.id, Remaining { new, review });
        }
        let (preset_of_deck, new_guarantees) =
            new_guarantees(lookup, &children, today);
        Self {
            remaining,
            parents,
            children,
            cap_new_to_review: !new_cards_ignore_review_limit,
            preset_of_deck,
            new_guarantees,
        }
    }

    fn reached(&self, deck_id: Id, kind: LimitKind) -> bool {
        let mut current = Some(deck_id);
        while let Some(id) = current {
            if self
                .remaining
                .get(&id)
                .is_some_and(|entry| entry.get(kind) == 0)
            {
                return true;
            }
            current = self.parents.get(&id).copied();
        }
        false
    }

    /// True when the preset still owes new cards today for this deck.
    fn new_guaranteed(&self, deck_id: Id) -> bool {
        self.preset_of_deck
            .get(&deck_id)
            .and_then(|preset_id| self.new_guarantees.get(preset_id))
            .is_some_and(|remaining| *remaining > 0)
    }

    /// New-card limit reached with the preset guarantee still honored.
    fn reached_new(&self, deck_id: Id) -> bool {
        self.reached(deck_id, LimitKind::New) && !self.new_guaranteed(deck_id)
    }

    /// Counts one gathered new card against its preset guarantee.
    fn spend_new_guarantee(&mut self, deck_id: Id) {
        if let Some(preset_id) = self.preset_of_deck.get(&deck_id).copied()
            && let Some(remaining) = self.new_guarantees.get_mut(&preset_id)
        {
            *remaining = remaining.saturating_sub(1);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "limit decrements report every ancestor that changed"
    )]
    fn decrement(
        &mut self,
        deck_id: Id,
        kind: LimitKind,
        mut changed: impl FnMut(Id),
    ) {
        let mut current = Some(deck_id);
        while let Some(id) = current {
            if let Some(entry) = self.remaining.get_mut(&id) {
                let after = entry.get(kind).saturating_sub(1);
                entry.set(kind, after);
                if kind == LimitKind::Review && self.cap_new_to_review {
                    entry.new = entry.new.min(after);
                }
                changed(id);
            }
            current = self.parents.get(&id).copied();
        }
    }
}

/// Per-preset new-card guarantees left today, and each deck preset.
///
/// The guarantee spans every deck on the preset, including decks outside
/// the gathered subtree. A deck count includes its descendants, because
/// answers increment every ancestor, so each deck contributes only its own
/// introductions: its gated count minus its immediate children counts.
#[expect(
    clippy::type_complexity,
    reason = "the run returns the deck presets and the remaining guarantees"
)]
fn new_guarantees(
    lookup: &DeckLookup<'_>,
    children: &HashMap<Id, Vec<Id>>,
    today: u32,
) -> (HashMap<Id, Id>, HashMap<Id, u32>) {
    let gated_new = |deck: &EffectiveDeck| {
        if deck.common.last_day_studied == today {
            u32::try_from(deck.common.new_studied).unwrap_or(0)
        } else {
            0
        }
    };
    let mut preset_of_deck = HashMap::new();
    let mut minimums: HashMap<Id, u32> = HashMap::new();
    let mut done: HashMap<Id, u32> = HashMap::new();
    for deck in lookup.decks {
        let _ = preset_of_deck.insert(deck.id, deck.preset_id);
        let minimum = lookup
            .presets
            .get(&deck.preset_id)
            .map_or(0, |entry| entry.new_per_day_minimum);
        let _ = minimums.entry(deck.preset_id).or_insert(minimum);
        let children_new = children.get(&deck.id).map_or(0, |kids| {
            kids.iter().fold(0_u32, |total, kid| {
                let kid_new =
                    lookup.by_id.get(kid).map_or(0, |entry| gated_new(entry));
                total.saturating_add(kid_new)
            })
        });
        let own = gated_new(deck).saturating_sub(children_new);
        let entry = done.entry(deck.preset_id).or_insert(0);
        *entry = entry.saturating_add(own);
    }
    let guarantees = minimums
        .into_iter()
        .map(|(preset_id, minimum)| {
            let introduced = done.get(&preset_id).copied().unwrap_or(0);
            (preset_id, minimum.saturating_sub(introduced))
        })
        .collect();
    (preset_of_deck, guarantees)
}

const fn current_limit(
    limit: &ranki_model::DayLimit,
    today: u32,
) -> Option<u32> {
    if limit.day == today {
        limit.limit
    } else {
        None
    }
}

#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Anki stores three independent sibling burying settings"
)]
pub(super) struct BuryRule {
    new: bool,
    review: bool,
    interday: bool,
}

impl BuryRule {
    const fn from_preset(preset: &DeckPreset) -> Self {
        Self {
            new: preset.bury_new,
            review: preset.bury_reviews,
            interday: preset.bury_interday_learning,
        }
    }

    fn of(deck_id: Id, by_deck: &HashMap<Id, Self>) -> Self {
        by_deck.get(&deck_id).copied().unwrap_or_default()
    }

    const fn merge(&mut self, other: Self) {
        self.new |= other.new;
        self.review |= other.review;
        self.interday |= other.interday;
    }

    fn buries(self, kind: LimitKind, interday: bool) -> bool {
        if interday {
            self.interday
        } else if kind == LimitKind::Review {
            self.review
        } else {
            self.new
        }
    }
}

pub(super) struct DeckLookup<'a> {
    decks: &'a [EffectiveDeck],
    by_id: HashMap<Id, &'a EffectiveDeck>,
    by_name: HashMap<&'a str, Id>,
    presets: HashMap<Id, &'a DeckPreset>,
    pub(super) bury_rules: HashMap<Id, BuryRule>,
}

impl<'a> DeckLookup<'a> {
    pub(super) fn new(
        decks: &'a [EffectiveDeck],
        presets: &'a [DeckPreset],
    ) -> Self {
        let mut by_id = HashMap::with_capacity(decks.len());
        let mut by_name = HashMap::with_capacity(decks.len());
        for deck in decks {
            let _ = by_id.entry(deck.id).or_insert(deck);
            let _ = by_name.entry(deck.name.as_str()).or_insert(deck.id);
        }
        let mut preset_by_id = HashMap::with_capacity(presets.len());
        for preset in presets {
            let _ = preset_by_id.entry(preset.id).or_insert(preset);
        }
        let bury_rules = decks
            .iter()
            .filter_map(|deck| {
                preset_by_id
                    .get(&deck.preset_id)
                    .map(|preset| (deck.id, BuryRule::from_preset(preset)))
            })
            .collect();
        Self {
            decks,
            by_id,
            by_name,
            presets: preset_by_id,
            bury_rules,
        }
    }
}

pub(super) struct Gather<'a> {
    pub(super) conn: &'a Connection,
    pub(super) filter: String,
    pub(super) params: Vec<SqlValue>,
    pub(super) limits: Limits,
    pub(super) bury_rules: HashMap<Id, BuryRule>,
    pub(super) seen_notes: HashMap<Id, BuryRule>,
    pub(super) intraday: Vec<Card>,
    pub(super) day_learning: Vec<Card>,
    pub(super) review: Vec<Card>,
    pub(super) new: Vec<Card>,
    pub(super) deck_order: Vec<Id>,
    pub(super) root: Option<Id>,
}

impl Gather<'_> {
    fn root_reached(&self, kind: LimitKind) -> bool {
        match kind {
            // A spent root limit must not stop the gather here. A child on
            // another preset can still hold a guarantee, and the pending
            // set plus per-card checks already gate every deck.
            LimitKind::New => false,
            LimitKind::Review => {
                self.root.is_some_and(|id| self.limits.reached(id, kind))
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a branch probe needs its queue, due day and limit kind"
    )]
    fn pending_decks(
        &self,
        queue: i64,
        today: i64,
        kind: LimitKind,
    ) -> Result<HashSet<Id>, StoreError> {
        let sql = format!(
            "SELECT DISTINCT c.did FROM cards c WHERE c.queue = ? \
             AND c.due <= ? AND {}",
            self.filter
        );
        let mut parameters =
            vec![SqlValue::Integer(queue), SqlValue::Integer(today)];
        parameters.extend(self.params.iter().cloned());
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), |row| row.get::<_, Id>(0))
            .map_err(backend)?;
        let mut with_cards = HashSet::new();
        for row in rows {
            let _ = with_cards.insert(row.map_err(backend)?);
        }
        Ok(self
            .deck_order
            .iter()
            .copied()
            .filter(|id| {
                with_cards.contains(id)
                    && (match kind {
                        LimitKind::New => !self.limits.reached_new(*id),
                        LimitKind::Review => !self.limits.reached(*id, kind),
                    })
            })
            .collect())
    }

    fn note_home_seen(&mut self, note_id: Id, home_deck: Id) {
        let rule = BuryRule::of(home_deck, &self.bury_rules);
        let entry = self.seen_notes.entry(note_id).or_insert(rule);
        entry.merge(rule);
    }

    fn note_seen(&mut self, card: &Card) {
        self.note_home_seen(
            card.note_id,
            home_deck(card.deck_id, card.original_deck_id),
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "pending pruning needs the branch set, changed ids and limit kind"
    )]
    fn prune_pending(
        &self,
        pending: &mut HashSet<Id>,
        changed: &[Id],
        kind: LimitKind,
    ) {
        if kind == LimitKind::New {
            // A preset guarantee can reopen a deck whose own or parent
            // limit is spent, so prune by the guarantee-aware check. Skip
            // the scan until a changed deck actually reaches its limit.
            let spent = changed
                .iter()
                .any(|id| self.limits.reached(*id, LimitKind::New));
            if spent {
                pending.retain(|id| !self.limits.reached_new(*id));
            }
            return;
        }
        for id in changed {
            if !self.limits.reached(*id, kind) {
                continue;
            }
            let mut stack = vec![*id];
            while let Some(id) = stack.pop() {
                let _ = pending.remove(&id);
                if let Some(children) = self.limits.children.get(&id) {
                    stack.extend(children.iter().copied());
                }
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "burying needs the card, kind and gathered queue"
    )]
    fn keep(&mut self, card: &Card, kind: LimitKind, interday: bool) -> bool {
        let previous = self.seen_notes.get(&card.note_id).copied();
        self.note_seen(card);
        !previous.is_some_and(|rule| rule.buries(kind, interday))
    }

    pub(super) fn gather_intraday(
        &mut self,
        cutoff: i64,
        limit: usize,
    ) -> Result<(), StoreError> {
        let source = format!(
            "FROM cards c WHERE c.queue IN (1, 4) AND c.due <= ? AND {}",
            self.filter
        );
        let order = "ORDER BY (c.reps = 0), c.due, c.id";
        let cheap_sql = format!("SELECT c.nid, c.did, c.odid {source} {order}");
        let mut parameters = vec![SqlValue::Integer(cutoff)];
        parameters.extend(self.params.iter().cloned());
        let mut statement =
            self.conn.prepare_cached(&cheap_sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters.clone()), |row| {
                Ok((
                    row.get::<_, Id>(0)?,
                    row.get::<_, Id>(1)?,
                    row.get::<_, Id>(2)?,
                ))
            })
            .map_err(backend)?;
        let mut seen = 0_usize;
        for row in rows {
            seen = seen.saturating_add(1);
            let (note_id, deck_id, original_deck_id) = row.map_err(backend)?;
            let home = home_deck(deck_id, original_deck_id);
            self.note_home_seen(note_id, home);
        }
        drop(statement);
        if seen == 0 {
            return Ok(());
        }

        let full_sql =
            format!("SELECT {} {source} {order} LIMIT ?", card_columns_c());
        let mut parameters = vec![SqlValue::Integer(cutoff)];
        parameters.extend(self.params.iter().cloned());
        parameters
            .push(SqlValue::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        let mut statement =
            self.conn.prepare_cached(&full_sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), card_from_row)
            .map_err(backend)?;
        for row in rows {
            self.intraday.push(row.map_err(backend)?);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a due query needs its queue, order and time window"
    )]
    fn gather_due(
        &mut self,
        queue: i64,
        kind: LimitKind,
        order: &str,
        today: i64,
    ) -> Result<(), StoreError> {
        if self.root_reached(LimitKind::Review) {
            return Ok(());
        }
        let mut pending =
            self.pending_decks(queue, today, LimitKind::Review)?;
        if pending.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "SELECT {} FROM cards c WHERE c.queue = ? AND c.due <= ? AND {} ORDER BY {}",
            card_columns_c(),
            self.filter,
            order
        );
        let mut parameters =
            vec![SqlValue::Integer(queue), SqlValue::Integer(today)];
        parameters.extend(self.params.iter().cloned());
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), card_from_row)
            .map_err(backend)?;
        let mut changed = Vec::new();
        for row in rows {
            let card = row.map_err(backend)?;
            if self.limits.reached(card.deck_id, LimitKind::Review)
                || !self.keep(&card, kind, queue == 3)
            {
                continue;
            }
            changed.clear();
            self.limits
                .decrement(card.deck_id, LimitKind::Review, |id| {
                    changed.push(id);
                });
            let target = if queue == 3 {
                &mut self.day_learning
            } else {
                &mut self.review
            };
            target.push(card);
            self.prune_pending(&mut pending, &changed, LimitKind::Review);
            if pending.is_empty() {
                break;
            }
            if self.root_reached(LimitKind::Review) {
                break;
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "new-card gathering needs its priority, sort and day"
    )]
    pub(super) fn gather_new(
        &mut self,
        priority: u32,
        sort_order: u32,
        today: u32,
    ) -> Result<(), StoreError> {
        if self.root_reached(LimitKind::New) {
            return Ok(());
        }
        let mut pending = self.pending_decks(0, i64::MAX, LimitKind::New)?;
        if pending.is_empty() {
            return Ok(());
        }
        let salt = today.wrapping_mul(2_654_435_761);
        let by_deck = matches!(priority, 0 | 5);
        if by_deck {
            let decks = self.deck_order.clone();
            for deck_id in decks {
                if pending.is_empty() {
                    break;
                }
                if self.root_reached(LimitKind::New) {
                    break;
                }
                let order = if priority == 5 {
                    format!("fnvhash(c.nid, {salt}), c.ord")
                } else {
                    String::from("c.due, c.ord")
                };
                self.gather_new_deck(deck_id, &order, &mut pending)?;
            }
        } else {
            let order = match priority {
                2 => String::from("c.due DESC, c.ord"),
                3 => format!("fnvhash(c.nid, {salt}), c.ord"),
                4 => format!("fnvhash(c.id, {salt})"),
                _ => String::from("c.due, c.ord"),
            };
            self.gather_new_deck(0, &order, &mut pending)?;
        }
        match sort_order {
            0 => self.new.sort_by_key(|card| card.ordinal),
            2 => self.new.sort_by_key(|card| {
                (card.ordinal, fnv_hash(card.id, i64::from(today)))
            }),
            3 => self.new.sort_by_key(|card| {
                (fnv_hash(card.note_id, i64::from(today)), card.ordinal)
            }),
            4 => self
                .new
                .sort_by_key(|card| fnv_hash(card.id, i64::from(today))),
            _ => {}
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "new-card gathering needs its deck, order and pending branches"
    )]
    fn gather_new_deck(
        &mut self,
        deck_id: Id,
        order: &str,
        pending: &mut HashSet<Id>,
    ) -> Result<(), StoreError> {
        if pending.is_empty()
            || (deck_id != 0 && self.limits.reached_new(deck_id))
            || self.root_reached(LimitKind::New)
        {
            return Ok(());
        }
        let filter = if deck_id == 0 {
            self.filter.clone()
        } else {
            format!("c.did = {deck_id}")
        };
        let sql = format!(
            "SELECT {} FROM cards c WHERE c.queue = 0 AND {filter} ORDER BY {order}",
            card_columns_c()
        );
        let mut parameters = Vec::new();
        if deck_id == 0 {
            parameters.extend(self.params.iter().cloned());
        }
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), card_from_row)
            .map_err(backend)?;
        let mut changed = Vec::new();
        for row in rows {
            let card = row.map_err(backend)?;
            if self.limits.reached_new(card.deck_id)
                || !self.keep(&card, LimitKind::New, false)
            {
                continue;
            }
            changed.clear();
            self.limits.decrement(card.deck_id, LimitKind::New, |id| {
                changed.push(id);
            });
            self.limits.spend_new_guarantee(card.deck_id);
            self.new.push(card);
            self.prune_pending(&mut *pending, &changed, LimitKind::New);
            if pending.is_empty()
                || (deck_id != 0 && self.limits.reached_new(deck_id))
                || self.root_reached(LimitKind::New)
            {
                break;
            }
        }
        Ok(())
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "queue building resolves options, limits and all four gather paths"
)]
pub fn gather_due_cards(
    conn: &Connection,
    deck_id: Option<Id>,
    limit: usize,
    now_secs: i64,
    timing: Timing,
    real_today: u32,
    decks: &[EffectiveDeck],
    presets: &[DeckPreset],
) -> Result<Vec<Card>, StoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let today = i64::from(timing.days_elapsed);
    let config = queue_config(conn);
    unbury_if_day_rolled_over(conn, real_today)?;
    let learn_ahead = config.learn_ahead;
    let new_ignores_review = config.new_ignores_review;
    let all_parent_limits = config.all_parents;

    let root = deck_id.and_then(|id| decks.iter().find(|deck| deck.id == id));
    if deck_id.is_some() && root.is_none() {
        return Ok(Vec::new());
    }
    let lookup = DeckLookup::new(decks, presets);
    let candidates: Vec<Id> = root.map_or_else(
        || decks.iter().map(|deck| deck.id).collect(),
        |selected| {
            let prefix = format!("{}::", selected.name);
            decks
                .iter()
                .filter(|deck| {
                    deck.id == selected.id || deck.name.starts_with(&prefix)
                })
                .map(|deck| deck.id)
                .collect()
        },
    );
    let mut limit_ids = candidates.clone();
    if all_parent_limits && let Some(selected) = root {
        for (index, _) in selected.name.match_indices("::") {
            if let Some(parent) = lookup.by_name.get(&selected.name[..index]) {
                limit_ids.push(*parent);
            }
        }
    }
    let mut candidates = candidates;
    candidates.sort_unstable();
    candidates.dedup();
    limit_ids.sort_unstable();
    limit_ids.dedup();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; candidates.len()].join(", ");
    let filter = format!("c.did IN ({placeholders})");
    let params: Vec<SqlValue> =
        candidates.iter().map(|id| SqlValue::Integer(*id)).collect();
    let limits = Limits::build(
        &lookup,
        &limit_ids,
        timing.days_elapsed,
        new_ignores_review,
    );
    let candidate_set: HashSet<Id> = candidates.iter().copied().collect();
    let mut keyed: Vec<(Vec<&str>, Id)> = decks
        .iter()
        .filter(|deck| candidate_set.contains(&deck.id))
        .map(|deck| (deck.name.split("::").collect(), deck.id))
        .collect();
    keyed.sort_by(|left, right| left.0.cmp(&right.0));
    let deck_order: Vec<Id> = keyed.into_iter().map(|(_, id)| id).collect();
    let rank_sql = deck_rank_sql(&deck_order);
    let mut gather = Gather {
        conn,
        filter,
        params,
        limits,
        bury_rules: lookup.bury_rules,
        seen_notes: HashMap::new(),
        intraday: Vec::new(),
        day_learning: Vec::new(),
        review: Vec::new(),
        new: Vec::new(),
        deck_order,
        root: root.map(|deck| deck.id),
    };
    gather.gather_intraday(now_secs.saturating_add(learn_ahead), limit)?;
    let sort_root =
        root.or_else(|| decks.iter().find(|deck| deck.id == DEFAULT_DECK_ID));
    let root_preset =
        sort_root.and_then(|deck| lookup.presets.get(&deck.preset_id).copied());
    let review_order = root_preset.map_or(0, |preset| preset.review_order);
    let order = review_order_sql(review_order, today, &rank_sql);
    gather.gather_due(3, LimitKind::Review, &order, today)?;
    gather.gather_due(2, LimitKind::Review, &order, today)?;
    let gather_priority =
        root_preset.map_or(0, |preset| preset.new_card_gather_priority);
    let new_sort = root_preset.map_or(0, |preset| preset.new_card_sort_order);
    gather.gather_new(gather_priority, new_sort, timing.days_elapsed)?;

    let interday_mix =
        root_preset.map_or(0, |preset| preset.interday_learning_mix);
    let new_mix = root_preset.map_or(0, |preset| preset.new_mix);
    let due_cards = merge(gather.review, gather.day_learning, interday_mix);
    let mixed = merge(due_cards, gather.new, new_mix);
    let mut cards = gather.intraday;
    cards.extend(mixed);
    cards.truncate(limit);
    Ok(cards)
}

/// Caps each deck's displayed counts by the daily limits it still has.
///
/// Children are totalled first so a subdeck keeps its own budget while the
/// parent caps the mixed sum of its subtree, which is what Anki's deck tree
/// shows. `applyAllParentLimits` additionally caps a deck by its ancestors.
#[expect(
    clippy::too_many_arguments,
    reason = "counts, decks, presets and the connection are all distinct inputs"
)]
pub fn capped_deck_totals(
    conn: &Connection,
    own: &HashMap<Id, RawCounts>,
    decks: &[EffectiveDeck],
    presets: &[DeckPreset],
    today: u32,
) -> HashMap<Id, DeckStats> {
    let config = queue_config(conn);
    let lookup = DeckLookup::new(decks, presets);
    let active: Vec<Id> = decks
        .iter()
        .filter(|deck| deck.kind == DeckKind::Normal)
        .map(|deck| deck.id)
        .collect();
    let mut limits =
        Limits::build(&lookup, &active, today, config.new_ignores_review);
    if config.all_parents {
        cap_children_to_parents(&mut limits, decks);
    }
    let mut by_depth: Vec<(usize, Id)> = decks
        .iter()
        .map(|deck| (deck.name.matches("::").count(), deck.id))
        .collect();
    by_depth.sort_unstable_by_key(|entry| Reverse(entry.0));
    let mut totals = HashMap::with_capacity(decks.len());
    let mut served_days = HashMap::with_capacity(decks.len());
    for (_, id) in by_depth {
        let raw = own.get(&id).copied().unwrap_or_default();
        let mut total = raw.stats;
        let mut days = raw.day_learning;
        for child in limits.children.get(&id).into_iter().flatten() {
            if let Some(counts) = totals.get(child) {
                add_deck_stats(&mut total, *counts);
            }
            days = days
                .saturating_add(served_days.get(child).copied().unwrap_or(0));
        }
        let mut spent_days = days;
        if let Some(remaining) = limits.remaining.get(&id).copied() {
            let review_room =
                usize::try_from(remaining.review).unwrap_or(usize::MAX);
            let day_room = days.min(review_room);
            let reviews_left = review_room.saturating_sub(day_room);
            let review = total.review_cards.min(reviews_left);
            let mut new = total
                .new_cards
                .min(usize::try_from(remaining.new).unwrap_or(usize::MAX));
            if limits.cap_new_to_review {
                new = new.min(reviews_left.saturating_sub(review));
            }
            total.learning_cards = total
                .learning_cards
                .saturating_sub(days)
                .saturating_add(day_room);
            total.new_cards = new;
            total.review_cards = review;
            spent_days = day_room;
        }
        let _ = served_days.insert(id, spent_days);
        let _ = totals.insert(id, total);
    }
    totals
}

fn cap_children_to_parents(limits: &mut Limits, decks: &[EffectiveDeck]) {
    let mut by_depth: Vec<(usize, Id)> = decks
        .iter()
        .map(|deck| (deck.name.matches("::").count(), deck.id))
        .collect();
    by_depth.sort_unstable_by_key(|entry| entry.0);
    for (_, id) in by_depth {
        let Some(parent) = limits.parents.get(&id).copied() else {
            continue;
        };
        let Some(parent_remaining) = limits.remaining.get(&parent).copied()
        else {
            continue;
        };
        if let Some(entry) = limits.remaining.get_mut(&id) {
            entry.review = entry.review.min(parent_remaining.review);
            entry.new = entry.new.min(parent_remaining.new);
        }
    }
}
