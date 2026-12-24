use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::HashSet;
use std::iter::successors;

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
use crate::fnv_hash;
use crate::home_deck;
use crate::ops::decks::RawCounts;
use crate::ops::decks::add_deck_stats;
use crate::records::card_from_row;

const CARD_COLUMNS_C: &str = "c.id, c.nid, c.did, c.ord, c.mod, c.usn, c.type, \
    c.queue, c.due, c.ivl, c.factor, c.reps, c.lapses, c.left, c.odue, c.odid, \
    c.flags, c.data";

#[derive(Clone, Copy, PartialEq, Eq)]
enum LimitKind {
    New,
    Review,
}

#[derive(Clone, Copy)]
struct LimitSlot {
    deck_id: Id,
    kind: LimitKind,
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

    fn decrement(&mut self, kind: LimitKind, couples: bool) -> u32 {
        let after = self.get(kind).saturating_sub(1);
        self.set(kind, after);
        if couples && kind == LimitKind::Review {
            self.new = self.new.min(after);
        }
        after
    }
}

#[derive(Clone, Copy)]
struct LimitPolicy {
    today: u32,
    new_ignores_review: bool,
}

impl LimitPolicy {
    fn new_day(self, deck: &EffectiveDeck, preset: &DeckPreset) -> u32 {
        current_limit(&deck.overrides.new_today, self.today).unwrap_or_else(
            || deck.overrides.new_limit.unwrap_or(preset.new_per_day),
        )
    }

    fn review_day(self, deck: &EffectiveDeck, preset: &DeckPreset) -> u32 {
        current_limit(&deck.overrides.review_today, self.today).unwrap_or_else(
            || {
                deck.overrides
                    .review_limit
                    .unwrap_or(preset.reviews_per_day)
            },
        )
    }

    fn remaining(
        self,
        deck: &EffectiveDeck,
        preset: &DeckPreset,
    ) -> (Remaining, bool) {
        let new_day = self.new_day(deck, preset);
        let review_day = self.review_day(deck, preset);
        let studied_today = deck.common.last_day_studied == self.today;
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
        if !self.new_ignores_review {
            review = review.saturating_sub(new_done);
            new = new.min(review);
        }
        (Remaining { new, review }, new_day > 0)
    }

    fn deck_entry(
        self,
        lookup: &DeckLookup<'_>,
        id: Id,
    ) -> Option<(Id, Remaining, bool)> {
        let deck = lookup.by_id.get(&id)?;
        let default = DeckPreset::default();
        let preset = lookup
            .presets
            .get(&deck.preset_id)
            .copied()
            .unwrap_or(&default);
        let (entry, has_cap) = self.remaining(deck, preset);
        Some((deck.id, entry, has_cap))
    }
}

struct Limits {
    remaining: HashMap<Id, Remaining>,
    parents: HashMap<Id, Id>,
    children: HashMap<Id, Vec<Id>>,
    new_ignores_review: bool,
    guarantees: NewGuarantees,
    hard_new_caps: HashSet<Id>,
}

impl Limits {
    fn build(
        lookup: &DeckLookup<'_>,
        active: &[Id],
        policy: LimitPolicy,
    ) -> Self {
        let parents = parent_map(lookup);
        let children = child_map(lookup, &parents);
        let mut hard_new_caps = HashSet::new();
        let mut remaining = HashMap::with_capacity(active.len());
        for (deck_id, entry, has_cap) in active
            .iter()
            .filter_map(|id| policy.deck_entry(lookup, *id))
        {
            hard_new_caps.extend(has_cap.then_some(deck_id));
            let _ = remaining.insert(deck_id, entry);
        }
        let guarantees = NewGuarantees::build(lookup, &children, policy.today);
        Self {
            remaining,
            parents,
            children,
            new_ignores_review: policy.new_ignores_review,
            guarantees,
            hard_new_caps,
        }
    }

    const fn couples_new(&self) -> bool {
        !self.new_ignores_review
    }

    fn reached(&self, deck_id: Id, kind: LimitKind) -> bool {
        successors(Some(deck_id), |id| self.parents.get(id).copied()).any(
            |id| {
                self.remaining
                    .get(&id)
                    .is_some_and(|entry| entry.get(kind) == 0)
            },
        )
    }

    fn hard_ancestor_spent(&self, deck_id: Id) -> bool {
        successors(self.parents.get(&deck_id).copied(), |id| {
            self.parents.get(id).copied()
        })
        .any(|id| self.hard_cap_spent(id))
    }

    fn hard_cap_spent(&self, id: Id) -> bool {
        self.hard_new_caps.contains(&id)
            && self.remaining.get(&id).is_some_and(|entry| entry.new == 0)
    }

    fn reached_new(&self, deck_id: Id) -> bool {
        if !self.reached(deck_id, LimitKind::New) {
            return false;
        }
        if !self.guarantees.guaranteed(deck_id) {
            return true;
        }
        self.hard_ancestor_spent(deck_id)
    }

    fn spend_new_guarantee(&mut self, deck_id: Id) {
        self.guarantees.spend(deck_id);
    }

    fn decrement(&mut self, slot: LimitSlot, changed: &mut Vec<Id>) {
        let couples = self.couples_new();
        let path: Vec<Id> =
            successors(Some(slot.deck_id), |id| self.parents.get(id).copied())
                .collect();
        let decremented: Vec<Id> = path
            .into_iter()
            .filter_map(|id| {
                let entry = self.remaining.get_mut(&id)?;
                let _ = entry.decrement(slot.kind, couples);
                Some(id)
            })
            .collect();
        changed.extend(decremented);
    }

    fn cap_deck_to_parent(&mut self, id: Id) {
        let Some(parent) = self.parents.get(&id).copied() else {
            return;
        };
        let Some(parent_remaining) = self.remaining.get(&parent).copied()
        else {
            return;
        };
        if let Some(entry) = self.remaining.get_mut(&id) {
            entry.review = entry.review.min(parent_remaining.review);
            entry.new = entry.new.min(parent_remaining.new);
        }
    }

    fn prune_branch(&self, root: Id, decks: &mut HashSet<Id>) {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let _ = decks.remove(&id);
            stack.extend(self.children.get(&id).into_iter().flatten().copied());
        }
    }

    fn active_len(&self) -> usize {
        self.remaining.len()
    }

    fn child_ids(&self, id: Id) -> Vec<Id> {
        self.children
            .get(&id)
            .into_iter()
            .flatten()
            .copied()
            .collect()
    }

    fn remaining_of(&self, id: Id) -> Option<Remaining> {
        self.remaining.get(&id).copied()
    }
}

fn parent_map(lookup: &DeckLookup<'_>) -> HashMap<Id, Id> {
    let mut parents = HashMap::with_capacity(lookup.decks.len());
    for deck in lookup.decks {
        if let Some((parent, _)) = deck.name.rsplit_once("::")
            && let Some(id) = lookup.by_name.get(parent).copied()
        {
            let _ = parents.insert(deck.id, id);
        }
    }
    parents
}

fn child_map(
    lookup: &DeckLookup<'_>,
    parents: &HashMap<Id, Id>,
) -> HashMap<Id, Vec<Id>> {
    let mut children: HashMap<Id, Vec<Id>> = HashMap::new();
    for deck in lookup.decks {
        if let Some(parent) = parents.get(&deck.id) {
            children.entry(*parent).or_default().push(deck.id);
        }
    }
    children
}

struct NewGuarantees {
    preset_of_deck: HashMap<Id, Id>,
    remaining: HashMap<Id, u32>,
}

impl NewGuarantees {
    fn build(
        lookup: &DeckLookup<'_>,
        children: &HashMap<Id, Vec<Id>>,
        today: u32,
    ) -> Self {
        let mut preset_of_deck = HashMap::with_capacity(lookup.decks.len());
        let mut minimums: HashMap<Id, u32> = HashMap::new();
        let mut done: HashMap<Id, u32> = HashMap::new();
        for deck in lookup.decks {
            let _ = preset_of_deck.insert(deck.id, deck.preset_id);
            let minimum = lookup
                .presets
                .get(&deck.preset_id)
                .map_or(0, |entry| entry.new_per_day_minimum);
            let _ = minimums.entry(deck.preset_id).or_insert(minimum);
            let children_new = children
                .get(&deck.id)
                .into_iter()
                .flatten()
                .filter_map(|kid| lookup.by_id.get(kid))
                .map(|entry| gated_new(entry, today))
                .fold(0_u32, u32::saturating_add);
            let own = gated_new(deck, today).saturating_sub(children_new);
            let entry = done.entry(deck.preset_id).or_insert(0);
            *entry = entry.saturating_add(own);
        }
        let remaining = minimums
            .into_iter()
            .map(|(preset_id, minimum)| {
                let introduced = done.get(&preset_id).copied().unwrap_or(0);
                (preset_id, minimum.saturating_sub(introduced))
            })
            .collect();
        Self {
            preset_of_deck,
            remaining,
        }
    }

    fn guaranteed(&self, deck_id: Id) -> bool {
        self.preset_of_deck
            .get(&deck_id)
            .and_then(|preset_id| self.remaining.get(preset_id))
            .is_some_and(|remaining| *remaining > 0)
    }

    fn spend(&mut self, deck_id: Id) {
        if let Some(preset_id) = self.preset_of_deck.get(&deck_id).copied()
            && let Some(remaining) = self.remaining.get_mut(&preset_id)
        {
            *remaining = remaining.saturating_sub(1);
        }
    }
}

fn gated_new(deck: &EffectiveDeck, today: u32) -> u32 {
    if deck.common.last_day_studied == today {
        u32::try_from(deck.common.new_studied).unwrap_or(0)
    } else {
        0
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
pub struct BuryRule {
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
        if other.new {
            self.new = other.new;
        }
        if other.review {
            self.review = other.review;
        }
        if other.interday {
            self.interday = other.interday;
        }
    }

    const fn buries(self, context: BuryContext) -> bool {
        match context {
            BuryContext::New => self.new,
            BuryContext::ReviewSameDay => self.review,
            BuryContext::ReviewInterday => self.interday,
        }
    }
}

#[derive(Clone, Copy)]
enum BuryContext {
    New,
    ReviewSameDay,
    ReviewInterday,
}

pub struct DeckLookup<'a> {
    decks: &'a [EffectiveDeck],
    by_id: HashMap<Id, &'a EffectiveDeck>,
    by_name: HashMap<&'a str, Id>,
    presets: HashMap<Id, &'a DeckPreset>,
    bury_rules: HashMap<Id, BuryRule>,
}

impl<'a> DeckLookup<'a> {
    #[must_use]
    pub fn new(decks: &'a [EffectiveDeck], presets: &'a [DeckPreset]) -> Self {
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

#[derive(Clone, Copy)]
enum DueQueue {
    DayLearning,
    Review,
}

impl DueQueue {
    const fn code(self) -> i64 {
        match self {
            Self::DayLearning => 3,
            Self::Review => 2,
        }
    }

    const fn bury_context(self) -> BuryContext {
        match self {
            Self::DayLearning => BuryContext::ReviewInterday,
            Self::Review => BuryContext::ReviewSameDay,
        }
    }
}

#[derive(Clone, Copy)]
enum PendingQuery {
    New,
    Review(DueQueue),
}

#[derive(Default)]
struct PendingDecks {
    decks: HashSet<Id>,
}

impl PendingDecks {
    fn is_empty(&self) -> bool {
        self.decks.is_empty()
    }

    fn insert(&mut self, deck_id: Id) {
        let _ = self.decks.insert(deck_id);
    }

    fn prune_new(&mut self, limits: &Limits) {
        self.decks.retain(|id| !limits.reached_new(*id));
    }

    fn prune_review(&mut self, limits: &Limits, changed: &[Id]) {
        for id in changed {
            self.remove_reached(limits, *id);
        }
    }

    fn remove_reached(&mut self, limits: &Limits, id: Id) {
        if limits.reached(id, LimitKind::Review) {
            self.remove_branch(limits, id);
        }
    }

    fn remove_branch(&mut self, limits: &Limits, root: Id) {
        limits.prune_branch(root, &mut self.decks);
    }
}

#[derive(Clone, Copy)]
enum NewCardScope {
    All,
    Deck(Id),
}

impl NewCardScope {
    const fn deck_id(self) -> Option<Id> {
        match self {
            Self::All => None,
            Self::Deck(id) => Some(id),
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
    today: u32,
    pending_new: PendingDecks,
}

fn limit_reached(limits: &Limits, kind: LimitKind, deck_id: Id) -> bool {
    match kind {
        LimitKind::New => limits.reached_new(deck_id),
        LimitKind::Review => limits.reached(deck_id, kind),
    }
}

fn probe_pending_decks(
    gather: &Gather<'_>,
    query: PendingQuery,
) -> Result<PendingDecks, StoreError> {
    let (queue, due, kind) = match query {
        PendingQuery::New => (0, i64::MAX, LimitKind::New),
        PendingQuery::Review(queue) => {
            (queue.code(), i64::from(gather.today), LimitKind::Review)
        }
    };
    // One indexed existence probe per candidate deck instead of a
    // DISTINCT scan over every card in the queue: the scan visits
    // each pending card to learn what a handful of B-tree probes
    // answer directly.
    // deck_order already holds only candidate decks, so the
    // probe needs no candidate IN list: binding one per deck
    // would make the loop quadratic in deck count.
    let sql = "SELECT EXISTS(SELECT 1 FROM cards c WHERE c.did = ? \
         AND c.queue = ? AND c.due <= ?)";
    let mut statement = gather.conn.prepare_cached(sql).map_err(backend)?;
    let mut pending = PendingDecks::default();
    for deck_id in &gather.deck_order {
        if limit_reached(&gather.limits, kind, *deck_id) {
            continue;
        }
        let parameters = vec![
            SqlValue::Integer(*deck_id),
            SqlValue::Integer(queue),
            SqlValue::Integer(due),
        ];
        let has_cards: bool = statement
            .query_row(params_from_iter(parameters), |row| row.get(0))
            .map_err(backend)?;
        if has_cards {
            pending.insert(*deck_id);
        }
    }
    Ok(pending)
}

fn gather_due_queue(
    gather: &mut Gather<'_>,
    queue: DueQueue,
    order: &str,
) -> Result<(), StoreError> {
    if gather.root_reached(LimitKind::Review) {
        return Ok(());
    }
    let mut pending = gather.pending_decks(PendingQuery::Review(queue))?;
    if pending.is_empty() {
        return Ok(());
    }
    let today = i64::from(gather.today);
    let sql = format!(
        "SELECT {} FROM cards c WHERE c.queue = ? AND c.due <= ? AND {} ORDER BY {}",
        CARD_COLUMNS_C, gather.filter, order
    );
    let mut parameters =
        vec![SqlValue::Integer(queue.code()), SqlValue::Integer(today)];
    parameters.extend(gather.params.iter().cloned());
    let mut statement = gather.conn.prepare_cached(&sql).map_err(backend)?;
    let rows = statement
        .query_map(params_from_iter(parameters), card_from_row)
        .map_err(backend)?;
    let mut changed = Vec::new();
    for row in rows {
        let card = row.map_err(backend)?;
        if gather.limits.reached(card.deck_id, LimitKind::Review)
            || !gather.keep(&card, queue.bury_context())
        {
            continue;
        }
        changed.clear();
        gather.limits.decrement(
            LimitSlot {
                deck_id: card.deck_id,
                kind: LimitKind::Review,
            },
            &mut changed,
        );
        gather.push_due(queue, card);
        pending.prune_review(&gather.limits, &changed);
        if pending.is_empty() || gather.root_reached(LimitKind::Review) {
            break;
        }
    }
    Ok(())
}

fn gather_new_decks(
    gather: &mut Gather<'_>,
    priority: u32,
    salt: u32,
) -> Result<(), StoreError> {
    let decks = gather.deck_order.clone();
    for deck_id in decks {
        if gather.pending_new.is_empty() || gather.root_reached(LimitKind::New)
        {
            break;
        }
        let order = deck_new_order(priority, salt);
        gather.gather_new_deck(NewCardScope::Deck(deck_id), &order)?;
    }
    Ok(())
}

fn gather_new_from_scope(
    gather: &mut Gather<'_>,
    scope: NewCardScope,
    order: &str,
) -> Result<(), StoreError> {
    let deck_id = scope.deck_id();
    if gather.pending_new.is_empty()
        || deck_id.is_some_and(|id| gather.limits.reached_new(id))
        || gather.root_reached(LimitKind::New)
    {
        return Ok(());
    }
    let (filter, parameters) = match deck_id {
        Some(id) => (String::from("c.did = ?"), vec![SqlValue::Integer(id)]),
        None => (gather.filter.clone(), gather.params.clone()),
    };
    let sql = format!(
        "SELECT {CARD_COLUMNS_C} FROM cards c WHERE c.queue = 0 AND {filter} ORDER BY {order}"
    );
    let mut statement = gather.conn.prepare_cached(&sql).map_err(backend)?;
    let rows = statement
        .query_map(params_from_iter(parameters), card_from_row)
        .map_err(backend)?;
    let mut changed = Vec::new();
    for row in rows {
        let card = row.map_err(backend)?;
        if gather.limits.reached_new(card.deck_id)
            || !gather.keep(&card, BuryContext::New)
        {
            continue;
        }
        changed.clear();
        gather.limits.decrement(
            LimitSlot {
                deck_id: card.deck_id,
                kind: LimitKind::New,
            },
            &mut changed,
        );
        gather.limits.spend_new_guarantee(card.deck_id);
        gather.new.push(card);
        gather.pending_new.prune_new(&gather.limits);
        if gather.pending_new.is_empty()
            || deck_id.is_some_and(|id| gather.limits.reached_new(id))
            || gather.root_reached(LimitKind::New)
        {
            break;
        }
    }
    Ok(())
}

impl Gather<'_> {
    fn root_reached(&self, kind: LimitKind) -> bool {
        match kind {
            LimitKind::New => false,
            LimitKind::Review => {
                self.root.is_some_and(|id| self.limits.reached(id, kind))
            }
        }
    }

    fn pending_decks(
        &self,
        query: PendingQuery,
    ) -> Result<PendingDecks, StoreError> {
        probe_pending_decks(self, query)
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

    fn keep(&mut self, card: &Card, context: BuryContext) -> bool {
        let previous = self.seen_notes.get(&card.note_id).copied();
        self.note_seen(card);
        !previous.is_some_and(|rule| rule.buries(context))
    }

    pub fn gather_intraday(
        &mut self,
        cutoff: i64,
        limit: usize,
    ) -> Result<(), StoreError> {
        let source = format!(
            "FROM cards c WHERE c.queue IN (1, 4) AND c.due <= ? AND {}",
            self.filter
        );
        let seen = self.previsit_intraday(&source, cutoff)?;
        if seen == 0 {
            return Ok(());
        }
        let full_sql = format!(
            "SELECT {CARD_COLUMNS_C} {source} ORDER BY (c.reps = 0), c.due, c.id LIMIT ?"
        );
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

    fn previsit_intraday(
        &mut self,
        source: &str,
        cutoff: i64,
    ) -> Result<usize, StoreError> {
        let cheap_sql = format!(
            "SELECT c.nid, c.did, c.odid {source} ORDER BY (c.reps = 0), c.due, c.id"
        );
        let mut parameters = vec![SqlValue::Integer(cutoff)];
        parameters.extend(self.params.iter().cloned());
        let mut statement =
            self.conn.prepare_cached(&cheap_sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), |row| {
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
        Ok(seen)
    }

    fn gather_due(
        &mut self,
        queue: DueQueue,
        order: &str,
    ) -> Result<(), StoreError> {
        gather_due_queue(self, queue, order)
    }

    fn push_due(&mut self, queue: DueQueue, card: Card) {
        match queue {
            DueQueue::DayLearning => self.day_learning.push(card),
            DueQueue::Review => self.review.push(card),
        }
    }

    pub fn gather_new(
        &mut self,
        priority: u32,
        sort_order: u32,
    ) -> Result<(), StoreError> {
        if self.root_reached(LimitKind::New) {
            return Ok(());
        }
        self.pending_new = self.pending_decks(PendingQuery::New)?;
        if self.pending_new.is_empty() {
            return Ok(());
        }
        let today = self.today;
        let salt = today.wrapping_mul(2_654_435_761);
        if matches!(priority, 0 | 5) {
            self.gather_new_each_deck(priority, salt)?;
        } else {
            let order = shared_new_order(priority, salt);
            self.gather_new_deck(NewCardScope::All, &order)?;
        }
        sort_new_cards(&mut self.new, sort_order, today);
        Ok(())
    }

    fn gather_new_each_deck(
        &mut self,
        priority: u32,
        salt: u32,
    ) -> Result<(), StoreError> {
        gather_new_decks(self, priority, salt)
    }

    fn gather_new_deck(
        &mut self,
        scope: NewCardScope,
        order: &str,
    ) -> Result<(), StoreError> {
        gather_new_from_scope(self, scope, order)
    }
}

fn deck_new_order(priority: u32, salt: u32) -> String {
    if priority == 5 {
        format!("fnvhash(c.nid, {salt}), c.ord")
    } else {
        String::from("c.due, c.ord")
    }
}

fn shared_new_order(priority: u32, salt: u32) -> String {
    match priority {
        2 => String::from("c.due DESC, c.ord"),
        3 => format!("fnvhash(c.nid, {salt}), c.ord"),
        4 => format!("fnvhash(c.id, {salt})"),
        _ => String::from("c.due, c.ord"),
    }
}

fn sort_new_cards(cards: &mut [Card], sort_order: u32, today: u32) {
    let day = i64::from(today);
    match sort_order {
        0 => cards.sort_by_key(|card| card.ordinal),
        2 => cards.sort_by_key(|card| (card.ordinal, fnv_hash(card.id, day))),
        3 => cards
            .sort_by_key(|card| (fnv_hash(card.note_id, day), card.ordinal)),
        4 => cards.sort_by_key(|card| fnv_hash(card.id, day)),
        _ => {}
    }
}

pub struct QueueRequest {
    pub deck_id: Option<Id>,
    pub limit: usize,
    pub now_secs: i64,
    pub timing: Timing,
    pub real_today: u32,
}

impl QueueRequest {
    fn root<'a>(
        &self,
        decks: &'a [EffectiveDeck],
    ) -> Option<&'a EffectiveDeck> {
        self.deck_id
            .and_then(|id| decks.iter().find(|deck| deck.id == id))
    }
}

fn limit_ids(
    config: &super::config::QueueConfig,
    root: Option<&EffectiveDeck>,
    lookup: &DeckLookup<'_>,
) -> Vec<Id> {
    let decks = lookup.decks;
    let mut ids = candidate_ids(decks, root);
    if config.all_parents
        && let Some(selected) = root
    {
        ids.extend(ancestor_ids(selected, lookup));
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn candidate_ids(
    decks: &[EffectiveDeck],
    root: Option<&EffectiveDeck>,
) -> Vec<Id> {
    let Some(selected) = root else {
        return decks.iter().map(|deck| deck.id).collect();
    };
    let prefix = format!("{}::", selected.name);
    decks
        .iter()
        .filter(|deck| deck.id == selected.id || deck.name.starts_with(&prefix))
        .map(|deck| deck.id)
        .collect()
}

pub fn gather_due_cards(
    conn: &Connection,
    request: &QueueRequest,
    lookup: &DeckLookup<'_>,
) -> Result<Vec<Card>, StoreError> {
    if request.limit == 0 {
        return Ok(Vec::new());
    }
    let config = queue_config(conn);
    unbury_if_day_rolled_over(conn, request.real_today, config.last_unburied)?;
    let decks = lookup.decks;
    let root = request.root(decks);
    if request.deck_id.is_some() && root.is_none() {
        return Ok(Vec::new());
    }
    let candidates = candidate_ids(decks, root);
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let limit_ids = limit_ids(&config, root, lookup);
    let filter = did_filter(&candidates);
    let params: Vec<SqlValue> =
        candidates.iter().map(|id| SqlValue::Integer(*id)).collect();
    let policy = LimitPolicy {
        today: request.timing.days_elapsed,
        new_ignores_review: config.new_ignores_review,
    };
    let limits = Limits::build(lookup, &limit_ids, policy);
    let deck_order = ordered_candidate_decks(decks, &candidates);
    let rank_sql = deck_rank_sql(&deck_order);
    let mut gather = Gather {
        conn,
        filter,
        params,
        limits,
        bury_rules: lookup.bury_rules.clone(),
        seen_notes: HashMap::new(),
        intraday: Vec::new(),
        day_learning: Vec::new(),
        review: Vec::new(),
        new: Vec::new(),
        deck_order,
        root: root.map(|deck| deck.id),
        today: request.timing.days_elapsed,
        pending_new: PendingDecks::default(),
    };
    gather.gather_intraday(
        request.now_secs.saturating_add(config.learn_ahead),
        request.limit,
    )?;
    let sort_root =
        root.or_else(|| decks.iter().find(|deck| deck.id == DEFAULT_DECK_ID));
    let root_preset =
        sort_root.and_then(|deck| lookup.presets.get(&deck.preset_id).copied());
    let review_order = root_preset.map_or(0, |preset| preset.review_order);
    let today = i64::from(request.timing.days_elapsed);
    let order = review_order_sql(review_order, today, &rank_sql);
    gather.gather_due(DueQueue::DayLearning, &order)?;
    gather.gather_due(DueQueue::Review, &order)?;
    let gather_priority =
        root_preset.map_or(0, |preset| preset.new_card_gather_priority);
    let new_sort = root_preset.map_or(0, |preset| preset.new_card_sort_order);
    gather.gather_new(gather_priority, new_sort)?;
    let interday_mix =
        root_preset.map_or(0, |preset| preset.interday_learning_mix);
    let new_mix = root_preset.map_or(0, |preset| preset.new_mix);
    let due_cards = merge(gather.review, gather.day_learning, interday_mix);
    let mixed = merge(due_cards, gather.new, new_mix);
    let mut cards = gather.intraday;
    cards.extend(mixed);
    cards.truncate(request.limit);
    Ok(cards)
}

fn ancestor_ids(selected: &EffectiveDeck, lookup: &DeckLookup<'_>) -> Vec<Id> {
    let mut ids = Vec::new();
    for (index, _) in selected.name.match_indices("::") {
        if let Some(parent) = lookup.by_name.get(&selected.name[..index]) {
            ids.push(*parent);
        }
    }
    ids
}

fn did_filter(candidates: &[Id]) -> String {
    let placeholders = vec!["?"; candidates.len()].join(", ");
    format!("c.did IN ({placeholders})")
}

fn ordered_candidate_decks(
    decks: &[EffectiveDeck],
    candidates: &[Id],
) -> Vec<Id> {
    let candidate_set: HashSet<Id> = candidates.iter().copied().collect();
    let mut keyed: Vec<(Vec<&str>, Id)> = decks
        .iter()
        .filter(|deck| candidate_set.contains(&deck.id))
        .map(|deck| (deck.name.split("::").collect(), deck.id))
        .collect();
    keyed.sort_by(|left, right| left.0.cmp(&right.0));
    keyed.into_iter().map(|(_, id)| id).collect()
}

pub struct QueueTotals<'a, 'd> {
    conn: &'a Connection,
    lookup: &'a DeckLookup<'d>,
    today: u32,
}

impl<'a, 'd> QueueTotals<'a, 'd> {
    #[must_use]
    pub const fn new(
        conn: &'a Connection,
        lookup: &'a DeckLookup<'d>,
        today: u32,
    ) -> Self {
        Self {
            conn,
            lookup,
            today,
        }
    }

    #[must_use]
    pub fn capped(
        &self,
        own: &HashMap<Id, RawCounts>,
    ) -> HashMap<Id, DeckStats> {
        let config = queue_config(self.conn);
        let decks = self.lookup.decks;
        let active: Vec<Id> = decks
            .iter()
            .filter(|deck| deck.kind == DeckKind::Normal)
            .map(|deck| deck.id)
            .collect();
        let policy = LimitPolicy {
            today: self.today,
            new_ignores_review: config.new_ignores_review,
        };
        let mut limits = Limits::build(self.lookup, &active, policy);
        let order = if config.all_parents {
            forward_depth_ids(decks)
        } else {
            Vec::new()
        };
        for id in order {
            limits.cap_deck_to_parent(id);
        }
        let order = reverse_depth_ids(decks);
        TotalAccumulator::new(own, &limits).fill(&order)
    }
}

fn reverse_depth_ids(decks: &[EffectiveDeck]) -> Vec<Id> {
    let mut by_depth: Vec<(usize, Id)> = decks
        .iter()
        .map(|deck| (deck.name.matches("::").count(), deck.id))
        .collect();
    by_depth.sort_unstable_by_key(|entry| Reverse(entry.0));
    by_depth.into_iter().map(|(_, id)| id).collect()
}

fn forward_depth_ids(decks: &[EffectiveDeck]) -> Vec<Id> {
    let mut by_depth: Vec<(usize, Id)> = decks
        .iter()
        .map(|deck| (deck.name.matches("::").count(), deck.id))
        .collect();
    by_depth.sort_unstable_by_key(|entry| entry.0);
    by_depth.into_iter().map(|(_, id)| id).collect()
}

struct DeckTotal {
    stats: DeckStats,
    days: usize,
}

impl DeckTotal {
    fn apply_limits(&mut self, remaining: Remaining, couples_new: bool) {
        let review_room =
            usize::try_from(remaining.review).unwrap_or(usize::MAX);
        let day_room = self.days.min(review_room);
        let reviews_left = review_room.saturating_sub(day_room);
        let review = self.stats.review_cards.min(reviews_left);
        let new_cap = usize::try_from(remaining.new).unwrap_or(usize::MAX);
        let mut new = self.stats.new_cards.min(new_cap);
        if couples_new {
            new = new.min(reviews_left.saturating_sub(review));
        }
        self.stats.learning_cards = self
            .stats
            .learning_cards
            .saturating_sub(self.days)
            .saturating_add(day_room);
        self.stats.new_cards = new;
        self.stats.review_cards = review;
        self.days = day_room;
    }
}

struct TotalAccumulator<'a> {
    own: &'a HashMap<Id, RawCounts>,
    limits: &'a Limits,
    totals: HashMap<Id, DeckStats>,
    served_days: HashMap<Id, usize>,
}

impl<'a> TotalAccumulator<'a> {
    fn new(own: &'a HashMap<Id, RawCounts>, limits: &'a Limits) -> Self {
        Self {
            own,
            limits,
            totals: HashMap::with_capacity(limits.active_len()),
            served_days: HashMap::with_capacity(limits.active_len()),
        }
    }

    fn fill(mut self, order: &[Id]) -> HashMap<Id, DeckStats> {
        for id in order {
            self.build_one(*id);
        }
        self.totals
    }

    fn build_one(&mut self, id: Id) {
        let raw = self.own.get(&id).copied().unwrap_or_default();
        let mut combined = DeckTotal {
            stats: raw.stats,
            days: raw.day_learning,
        };
        for child in self.limits.child_ids(id) {
            combined.days = combined.days.saturating_add(
                self.served_days.get(&child).copied().unwrap_or(0),
            );
            let counts = self.totals.get(&child).copied().unwrap_or_default();
            add_deck_stats(&mut combined.stats, counts);
        }
        if let Some(remaining) = self.limits.remaining_of(id) {
            combined.apply_limits(remaining, self.limits.couples_new());
        }
        let _ = self.served_days.insert(id, combined.days);
        let _ = self.totals.insert(id, combined.stats);
    }
}
