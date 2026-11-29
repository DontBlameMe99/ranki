//! Anki's due-queue model: limits, gather order, mixing and sibling burying.

use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write as _;

use rand::RngExt as _;
use rand::SeedableRng as _;
use rand::rngs::StdRng;
use ranki_model::Card;
use ranki_model::CardType;
use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;

use crate::anki;
use crate::backend;
use crate::fnv_hash;
use crate::home_deck;
use crate::options;
use crate::records;
use crate::records::card_from_row;
use ranki_model::DEFAULT_DECK_ID;

const DEFAULT_LEARN_AHEAD_SECS: i64 = 1200;
const UNIX_DUE_THRESHOLD: i64 = 1_000_000_000;

const CARD_COLUMNS: &str = concat!(
    "SELECT c.id, c.nid, c.did, c.ord, c.mod, c.usn, c.type, c.queue, c.due, c.ivl, ",
    "c.factor, c.reps, c.lapses, c.left, c.odue, c.odid, c.flags, c.data FROM cards c ",
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum LimitKind {
    New,
    Review,
}

#[derive(Clone, Copy)]
struct Remaining {
    new: u32,
    review: u32,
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

struct Limits {
    remaining: HashMap<Id, Remaining>,
    parents: HashMap<Id, Id>,
    children: HashMap<Id, Vec<Id>>,
    cap_new_to_review: bool,
}

impl Limits {
    #[expect(
        clippy::too_many_arguments,
        reason = "limit construction needs decks, presets and today's state"
    )]
    fn build(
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
        Self {
            remaining,
            parents,
            children,
            cap_new_to_review: !new_cards_ignore_review_limit,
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
struct BuryRule {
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

struct DeckLookup<'a> {
    decks: &'a [EffectiveDeck],
    by_id: HashMap<Id, &'a EffectiveDeck>,
    by_name: HashMap<&'a str, Id>,
    presets: HashMap<Id, &'a DeckPreset>,
    bury_rules: HashMap<Id, BuryRule>,
}

impl<'a> DeckLookup<'a> {
    fn new(decks: &'a [EffectiveDeck], presets: &'a [DeckPreset]) -> Self {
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

struct Gather<'a> {
    conn: &'a Connection,
    filter: String,
    params: Vec<SqlValue>,
    limits: Limits,
    bury_rules: HashMap<Id, BuryRule>,
    seen_notes: HashMap<Id, BuryRule>,
    intraday: Vec<Card>,
    day_learning: Vec<Card>,
    review: Vec<Card>,
    new: Vec<Card>,
    deck_order: Vec<Id>,
    root: Option<Id>,
}

impl Gather<'_> {
    fn root_reached(&self, kind: LimitKind) -> bool {
        self.root.is_some_and(|id| self.limits.reached(id, kind))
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
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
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
                with_cards.contains(id) && !self.limits.reached(*id, kind)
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

    fn gather_intraday(
        &mut self,
        cutoff: i64,
        limit: usize,
    ) -> Result<(), StoreError> {
        let source = format!(
            "FROM cards c WHERE c.queue = 1 AND c.due <= ? AND {}",
            self.filter
        );
        let order = "ORDER BY (c.reps = 0), c.due, c.id";
        let cheap_sql = format!("SELECT c.nid, c.did, c.odid {source} {order}");
        let mut parameters = vec![SqlValue::Integer(cutoff)];
        parameters.extend(self.params.iter().cloned());
        let mut statement = self.conn.prepare(&cheap_sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters.clone()), |row| {
                Ok((
                    row.get::<_, Id>(0)?,
                    row.get::<_, Id>(1)?,
                    row.get::<_, Id>(2)?,
                ))
            })
            .map_err(backend)?;
        for row in rows {
            let (note_id, deck_id, original_deck_id) = row.map_err(backend)?;
            let home = home_deck(deck_id, original_deck_id);
            self.note_home_seen(note_id, home);
        }
        drop(statement);

        let full_sql = format!(
            "SELECT c.id, c.nid, c.did, c.ord, c.mod, c.usn, c.type, c.queue, c.due, c.ivl, \
             c.factor, c.reps, c.lapses, c.left, c.odue, c.odid, c.flags, c.data \
             {source} {order} LIMIT ?"
        );
        let mut parameters = vec![SqlValue::Integer(cutoff)];
        parameters.extend(self.params.iter().cloned());
        parameters
            .push(SqlValue::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        let mut statement = self.conn.prepare(&full_sql).map_err(backend)?;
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
            "{CARD_COLUMNS}WHERE c.queue = ? AND c.due <= ? AND {} ORDER BY {}",
            self.filter, order
        );
        let mut parameters =
            vec![SqlValue::Integer(queue), SqlValue::Integer(today)];
        parameters.extend(self.params.iter().cloned());
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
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
    fn gather_new(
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
            || (deck_id != 0 && self.limits.reached(deck_id, LimitKind::New))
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
            "{CARD_COLUMNS}WHERE c.queue = 0 AND {filter} ORDER BY {order}"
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
            if self.limits.reached(card.deck_id, LimitKind::New)
                || !self.keep(&card, LimitKind::New, false)
            {
                continue;
            }
            changed.clear();
            self.limits.decrement(card.deck_id, LimitKind::New, |id| {
                changed.push(id);
            });
            self.new.push(card);
            self.prune_pending(&mut *pending, &changed, LimitKind::New);
            if pending.is_empty()
                || (deck_id != 0
                    && self.limits.reached(deck_id, LimitKind::New))
                || self.root_reached(LimitKind::New)
            {
                break;
            }
        }
        Ok(())
    }
}

fn review_order_sql(order: u32, today: i64, rank: &str) -> String {
    let hash = "fnvhash(c.id, c.mod)";
    match order {
        1 => format!("c.due, {rank}, {hash}"),
        2 => format!("{rank}, c.due, {hash}"),
        3 => format!("c.ivl, {hash}"),
        4 => format!("c.ivl DESC, {hash}"),
        5 => format!("c.factor, {hash}"),
        6 => format!("c.factor DESC, {hash}"),
        8 => hash.to_owned(),
        9 => String::from("c.nid, c.ord"),
        10 => String::from("c.nid DESC, c.ord"),
        12 => format!(
            "-(1 + CAST({today}-c.due+0.001 AS REAL)/MAX(c.ivl, 1)) ASC, {hash}"
        ),
        _ => format!("c.due, {hash}"),
    }
}

fn deck_rank_sql(order: &[Id]) -> String {
    let mut sql = String::from("CASE c.did");
    for (index, id) in order.iter().enumerate() {
        let _ = write!(sql, " WHEN {id} THEN {index}");
    }
    let _ = write!(sql, " ELSE {} END", order.len());
    sql
}

fn intersperse(one: Vec<Card>, two: Vec<Card>) -> Vec<Card> {
    let one_len = one.len();
    let two_len = two.len();
    if one_len == 0 {
        return two;
    }
    if two_len == 0 {
        return one;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "Anki's queue mixer uses f32 ratios"
    )]
    let ratio =
        (one_len.saturating_add(1)) as f32 / (two_len.saturating_add(1)) as f32;
    let mut result = Vec::with_capacity(one_len.saturating_add(two_len));
    let mut one_iter = one.into_iter().peekable();
    let mut two_iter = two.into_iter().peekable();
    let mut one_idx = 0_usize;
    let mut two_idx = 0_usize;
    while one_iter.peek().is_some() || two_iter.peek().is_some() {
        let take_two = if one_iter.peek().is_some() && two_iter.peek().is_some()
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "Anki's queue mixer uses f32 ratios"
            )]
            let position = (two_idx.saturating_add(1)) as f32 * ratio;
            #[expect(
                clippy::cast_precision_loss,
                reason = "Anki's queue mixer uses f32 ratios"
            )]
            let limit = (one_idx.saturating_add(1)) as f32;
            position < limit
        } else {
            two_iter.peek().is_some()
        };
        if take_two {
            if let Some(card) = two_iter.next() {
                result.push(card);
                two_idx = two_idx.saturating_add(1);
            }
        } else if let Some(card) = one_iter.next() {
            result.push(card);
            one_idx = one_idx.saturating_add(1);
        }
    }
    result
}

fn merge(one: Vec<Card>, two: Vec<Card>, mode: u32) -> Vec<Card> {
    match mode {
        1 => {
            let mut merged = one;
            merged.extend(two);
            merged
        }
        2 => {
            let mut merged = two;
            merged.extend(one);
            merged
        }
        _ => intersperse(one, two),
    }
}

fn read_config_value(conn: &Connection, key: &str) -> Option<Json> {
    let stored: Option<Vec<u8>> = conn
        .query_row("SELECT val FROM config WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .unwrap_or(None);
    if let Some(bytes) = stored
        && let Ok(value) = serde_json::from_slice::<Json>(&bytes)
    {
        return Some(value);
    }
    let path = format!("$.{key}");
    let value: Option<SqlValue> = conn
        .query_row(
            "SELECT json_extract(conf, ?1) FROM col WHERE id = 1",
            [path],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None);
    match value {
        Some(SqlValue::Integer(number)) => Some(json!(number)),
        Some(SqlValue::Real(number)) => Some(json!(number)),
        Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
        _ => None,
    }
}

pub fn config_number(conn: &Connection, key: &str, default: i64) -> i64 {
    read_config_value(conn, key)
        .and_then(|value| value.as_i64())
        .unwrap_or(default)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the Store contract returns a Result for collection reads"
)]
pub fn learn_ahead_secs(conn: &Connection) -> Result<i64, StoreError> {
    let secs = config_number(conn, "collapseTime", DEFAULT_LEARN_AHEAD_SECS);
    Ok(secs.clamp(0, 86_400))
}
#[expect(
    clippy::struct_excessive_bools,
    reason = "these flags mirror independent collection booleans"
)]
#[derive(Clone, Copy)]
struct QueueConfig {
    learn_ahead: i64,
    new_ignores_review: bool,
    all_parents: bool,
    last_unburied: i64,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            learn_ahead: DEFAULT_LEARN_AHEAD_SECS,
            new_ignores_review: false,
            all_parents: false,
            last_unburied: 0,
        }
    }
}

fn sql_number(value: SqlValue) -> Option<i64> {
    match value {
        SqlValue::Integer(number) => Some(number),
        SqlValue::Text(text) => text.parse().ok(),
        SqlValue::Real(_) | SqlValue::Null | SqlValue::Blob(_) => None,
    }
}

fn queue_config(conn: &Connection) -> QueueConfig {
    let mut config = QueueConfig::default();
    if let Ok(row) = conn.query_row(
        "SELECT json_extract(conf, '$.collapseTime'), \
         json_extract(conf, '$.newCardsIgnoreReviewLimit'), \
         json_extract(conf, '$.applyAllParentLimits'), \
         json_extract(conf, '$.lastUnburied') FROM col WHERE id = 1",
        [],
        |row| {
            Ok((
                row.get::<_, SqlValue>(0)?,
                row.get::<_, SqlValue>(1)?,
                row.get::<_, SqlValue>(2)?,
                row.get::<_, SqlValue>(3)?,
            ))
        },
    ) {
        if let Some(value) = sql_number(row.0) {
            config.learn_ahead = value;
        }
        config.new_ignores_review = sql_number(row.1) == Some(1);
        config.all_parents = sql_number(row.2) == Some(1);
        if let Some(value) = sql_number(row.3) {
            config.last_unburied = value;
        }
    }
    if let Ok(mut statement) = conn.prepare(
        "SELECT key, val FROM config WHERE key IN ('collapseTime', \
         'newCardsIgnoreReviewLimit', 'applyAllParentLimits', 'lastUnburied')",
    ) && let Ok(rows) = statement.query_map([], |row| {
        let key: String = row.get(0)?;
        let value: Vec<u8> = row.get(1)?;
        Ok((key, value))
    }) {
        for row in rows.flatten() {
            let parsed: Option<Json> = serde_json::from_slice(&row.1).ok();
            match (row.0.as_str(), parsed) {
                ("collapseTime", Some(value)) => {
                    if let Some(number) = value.as_i64() {
                        config.learn_ahead = number;
                    }
                }
                ("newCardsIgnoreReviewLimit", Some(value)) => {
                    config.new_ignores_review =
                        value.as_bool().unwrap_or(false);
                }
                ("applyAllParentLimits", Some(value)) => {
                    config.all_parents = value.as_bool().unwrap_or(false);
                }
                ("lastUnburied", Some(value)) => {
                    if let Some(number) = value.as_i64() {
                        config.last_unburied = number;
                    }
                }
                _ => {}
            }
        }
    }
    config.learn_ahead = config.learn_ahead.clamp(0, 86_400);
    config
}

fn set_config_number(
    conn: &Connection,
    key: &str,
    value: i64,
) -> Result<(), StoreError> {
    let encoded = value.to_string();
    if records::table_exists(conn, "config")? {
        conn.execute(
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs",
            params![key, anki::now_secs()?, encoded.as_bytes()],
        )
        .map_err(backend)?;
        return Ok(());
    }
    let col = records::read_col(conn)?;
    let mut config = crate::parse_conf(&col.conf)?;
    if let Some(object) = config.as_object_mut() {
        let _ = object.insert(key.to_owned(), json!(value));
    }
    let text = serde_json::to_string(&config).map_err(backend)?;
    conn.execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
        .map_err(backend)?;
    Ok(())
}

/// Reads Anki's collection-wide `newCardsIgnoreReviewLimit` flag.
pub fn new_cards_ignore_review_limit(conn: &Connection) -> bool {
    queue_config(conn).new_ignores_review
}

/// Writes Anki's collection-wide `newCardsIgnoreReviewLimit` flag.
///
/// Anki stores this flag in the collection config rather than on a deck
/// preset, so the deck options editor can show it but cannot scope it to one
/// deck.
pub fn write_new_cards_ignore_review_limit(
    conn: &Connection,
    value: bool,
) -> Result<(), StoreError> {
    const KEY: &str = "newCardsIgnoreReviewLimit";
    let encoded = serde_json::to_vec(&json!(value)).map_err(backend)?;
    if options::normalized(conn)? && records::table_exists(conn, "config")? {
        conn.execute(
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs",
            params![KEY, anki::now_secs()?, encoded],
        )
        .map_err(backend)?;
    } else {
        let col = records::read_col(conn)?;
        let mut config = crate::parse_conf(&col.conf)?;
        if let Some(object) = config.as_object_mut() {
            let _ = object.insert(KEY.to_owned(), json!(value));
        }
        let text = serde_json::to_string(&config).map_err(backend)?;
        conn.execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
            .map_err(backend)?;
    }
    let stamp = crate::col_stamp(&records::read_col(conn)?)?;
    conn.execute("UPDATE col SET mod = ?1 WHERE id = 1", [stamp.modified])
        .map_err(backend)?;
    Ok(())
}

pub const fn restore_queue(card_type: CardType, due: i64) -> i64 {
    match card_type {
        CardType::New => 0,
        CardType::Review => 2,
        CardType::Learning | CardType::Relearning => {
            if due > UNIX_DUE_THRESHOLD { 1 } else { 3 }
        }
    }
}

fn unbury_if_day_rolled_over(
    conn: &Connection,
    today: u32,
) -> Result<(), StoreError> {
    let transaction = conn.unchecked_transaction().map_err(backend)?;
    let last = config_number(&transaction, "lastUnburied", 0);
    if last >= i64::from(today) && last <= i64::from(today.saturating_add(7)) {
        return Ok(());
    }
    transaction
        .execute(
            "UPDATE cards SET queue = CASE \
             WHEN type = 2 THEN 2 \
             WHEN type IN (1, 3) AND due > ?1 THEN 1 \
             WHEN type IN (1, 3) THEN 3 \
             ELSE 0 END \
             WHERE queue IN (-2, -3)",
            [UNIX_DUE_THRESHOLD],
        )
        .map_err(backend)?;
    set_config_number(&transaction, "lastUnburied", i64::from(today))?;
    transaction.commit().map_err(backend)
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

/// Anki's seeded position for `new.order = Random`.
pub fn random_position(highest_position: u32) -> i64 {
    let mut rng = StdRng::seed_from_u64(u64::from(highest_position));
    let upper = highest_position.max(1000);
    let value = rng.random_range(1..upper);
    i64::from(value)
}

/// Position for a generated card under the destination deck's insert order.
pub fn new_card_position(next: i64, offset: i64, random: bool) -> i64 {
    if !random {
        return next.saturating_add(offset);
    }
    let highest = u32::try_from(next).unwrap_or(u32::MAX);
    random_position(highest)
}

#[cfg(test)]
mod tests {
    #![expect(
        unsafe_code,
        reason = "SQLite's progress callback is not exposed without a feature flag"
    )]
    use super::intersperse;
    use super::random_position;
    use super::{DeckLookup, Limits, gather_due_cards};
    use crate::Collection;
    use ranki_model::Card;
    use ranki_model::Store as _;
    use rusqlite::Connection;
    use rusqlite::ffi;
    use rusqlite::params;
    use std::ffi::c_int;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    #[test]
    fn random_positions_match_anki() {
        assert_eq!(random_position(5), 180);
        assert_eq!(random_position(500), 13);
        assert_eq!(random_position(5001), 3731);
    }

    #[test]
    fn mixer_spreads_cards_from_both_queues() {
        let card = |id| Card {
            id,
            note_id: id,
            deck_id: 1,
            ordinal: 0,
            modified: 0,
            usn: 0,
            card_type: ranki_model::CardType::New,
            queue: ranki_model::CardQueue::New,
            due: 0,
            interval: 0,
            factor: 0,
            reps: 0,
            lapses: 0,
            left: 0,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
        };
        let one: Vec<_> = (0..3).map(card).collect();
        let two: Vec<_> = (10..13).map(card).collect();
        let ids: Vec<_> =
            intersperse(one, two).iter().map(|card| card.id).collect();
        assert_eq!(ids, [0, 10, 1, 11, 2, 12]);
    }

    #[test]
    fn intraday_siblings_past_fetched_rows_still_bury_new_cards() {
        use super::{DeckLookup, Gather, Limits};
        use std::collections::HashMap;

        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let store = Collection::create(&path).expect("create");
        let mut preset = store.presets().expect("presets").remove(0);
        preset.bury_new = true;
        store.write_preset(&preset).expect("bury new");
        let now = test_now();
        {
            let conn = Connection::open(&path).expect("write connection");
            for index in 0..5 {
                conn.execute(
                    INSERT_CARD_SQL,
                    params![100 + index, 100 + index, 1, 1, 1, now - 5 + index],
                )
                .expect("fill intraday queue");
            }
            conn.execute(INSERT_CARD_SQL, params![200, 999, 1, 1, 1, now + 10])
                .expect("late intraday sibling");
            conn.execute(INSERT_CARD_SQL, params![201, 999, 1, 0, 0, 0])
                .expect("new sibling");
        }
        let (decks, presets) = store.queue_options().expect("queue options");
        let lookup = DeckLookup::new(&decks, &presets);
        let limits = Limits::build(&lookup, &[1], 0, false);
        let mut gather = Gather {
            conn: &store.conn,
            filter: String::from("1 = 1"),
            params: Vec::new(),
            limits,
            bury_rules: lookup.bury_rules,
            seen_notes: HashMap::new(),
            intraday: Vec::new(),
            day_learning: Vec::new(),
            review: Vec::new(),
            new: Vec::new(),
            deck_order: vec![1],
            root: None,
        };
        gather
            .gather_intraday(now.saturating_add(1_200), 2)
            .expect("intraday");
        assert_eq!(gather.intraday.len(), 2, "only two full rows fetched");
        gather.gather_new(0, 0, 0).expect("new");
        assert!(
            gather.new.is_empty(),
            "the unseen intraday sibling still buries its new card"
        );
    }

    #[test]
    fn many_nested_decks_gather_the_late_deck() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        store.create_deck("Root").expect("root deck");
        let mut last = 0;
        for index in 0..1_000 {
            last = store
                .create_deck(&format!("Root::Deck {index:04}"))
                .expect("child deck")
                .id;
        }
        {
            let conn = Connection::open(&path).expect("write connection");
            insert_queue_card(&conn, 500, 500, last, 2, 0);
        }
        let now = test_now();
        let ids: Vec<_> = store
            .due_cards(None, 20, now)
            .expect("due")
            .into_iter()
            .map(|card| card.id)
            .collect();
        assert_eq!(ids, [500]);
    }
    #[test]
    fn missing_presets_keep_default_daily_limits() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let store = Collection::create(&path).expect("create");
        let (mut decks, presets) =
            store.queue_options().expect("queue options");
        if let Some(deck) = decks.first_mut() {
            deck.preset_id = 999;
        }
        let lookup = DeckLookup::new(&decks, &presets);
        let limits = Limits::build(&lookup, &[1], 0, false);

        assert!(
            limits
                .remaining
                .get(&1)
                .is_some_and(|entry| { entry.new > 0 && entry.review > 0 })
        );
    }

    const EXHAUSTED_STEP_LIMIT: usize = 20_000;

    const INSERT_CARD_SQL: &str = "INSERT INTO cards \
         (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, lapses, left, \
         odue, odid, flags, data) VALUES (?1, ?2, ?3, 0, 0, 0, ?4, ?5, ?6, 1, 2500, 0, 0, 0, 0, \
         0, 0, '')";

    fn test_now() -> i64 {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs();
        i64::try_from(elapsed).expect("timestamp")
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the fixture inserts one complete card row"
    )]
    fn insert_queue_card(
        conn: &Connection,
        id: i64,
        note_id: i64,
        deck_id: i64,
        queue: i64,
        due: i64,
    ) {
        let card_type = if queue == 2 { 2 } else { 0 };
        conn.execute(
            INSERT_CARD_SQL,
            params![id, note_id, deck_id, card_type, queue, due],
        )
        .expect("insert card");
    }

    unsafe extern "C" fn count_step(context: *mut c_void) -> c_int {
        // SAFETY: `context` points at the `AtomicUsize` kept alive by the caller.
        let steps = unsafe { &*context.cast::<AtomicUsize>() };
        let _ = steps.fetch_add(1, Ordering::Relaxed);
        0
    }

    fn gather_all_decks(
        store: &mut Collection,
        now: i64,
    ) -> (Vec<Card>, usize) {
        let (decks, presets) = store.queue_options().expect("queue options");
        let timing = store.timing(now).expect("timing");
        let real_today = timing.days_elapsed;
        let steps = Arc::new(AtomicUsize::new(0));
        // SAFETY: `handle` belongs to the live connection and is used only here.
        let handle = unsafe { store.conn.handle() };
        let context = Arc::as_ptr(&steps).cast_mut().cast::<c_void>();
        // SAFETY: `count_step` reads `context` only while `steps` is alive, and the
        // handler is cleared before this function returns.
        unsafe {
            ffi::sqlite3_progress_handler(handle, 1, Some(count_step), context);
        }
        let result = gather_due_cards(
            &store.conn,
            None,
            20,
            now,
            timing,
            real_today,
            &decks,
            &presets,
        );
        // SAFETY: the connection handle is still live and owned by `store`.
        unsafe {
            ffi::sqlite3_progress_handler(handle, 1, None, null_mut());
        }
        (result.expect("gather"), steps.load(Ordering::Relaxed))
    }

    #[test]
    fn new_gather_stops_when_every_deck_limit_is_spent() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        let first = store.create_deck("First").expect("first deck");
        let second = store.create_deck("Second").expect("second deck");
        let mut preset = store.presets().expect("presets").remove(0);
        preset.new_per_day = 2;
        store.write_preset(&preset).expect("write preset");
        {
            let conn = Connection::open(&path).expect("write connection");
            for id in 10..2_010 {
                insert_queue_card(&conn, id, id, first.id, 0, id);
            }
            for id in 10_000..12_000 {
                insert_queue_card(&conn, id, id, second.id, 0, id);
            }
        }

        let now = test_now();
        let (cards, steps) = gather_all_decks(&mut store, now);
        let ids: Vec<_> = cards.iter().map(|card| card.id).collect();
        assert_eq!(ids, [10, 11, 10_000, 10_001]);
        assert!(steps < EXHAUSTED_STEP_LIMIT, "gather used {steps} VM steps");
    }

    #[test]
    fn review_gather_keeps_each_deck_budget_when_exhausted() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).expect("create");
        let first = store.create_deck("First").expect("first deck");
        let second = store.create_deck("Second").expect("second deck");
        let third = store.create_deck("Third").expect("third deck");
        let mut preset = store.presets().expect("presets").remove(0);
        preset.reviews_per_day = 2;
        store.write_preset(&preset).expect("write preset");
        {
            let conn = Connection::open(&path).expect("write connection");
            for (index, deck) in
                [first.id, second.id, third.id].into_iter().enumerate()
            {
                let offset = i64::try_from(index).expect("offset");
                for id in 1_000..2_000 {
                    insert_queue_card(
                        &conn,
                        (offset + 1) * 10_000 + id,
                        id + offset * 1_000,
                        deck,
                        2,
                        0,
                    );
                }
            }
        }

        let now = test_now();
        let (cards, _steps) = gather_all_decks(&mut store, now);
        assert_eq!(cards.len(), 6);
        for deck in [first.id, second.id, third.id] {
            assert_eq!(
                cards.iter().filter(|card| card.deck_id == deck).count(),
                2,
                "each deck keeps its review budget"
            );
        }
    }
}
