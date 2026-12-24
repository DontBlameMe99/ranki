//! A filtered deck is a saved search that moves cards: home deck in odid, old due in
//! odue, gathering position from -100000 as the new due.

use std::cmp::Ordering;
use std::fmt::Write as _;

use ranki_core::Store as _;
use ranki_model::DeckKind;
use ranki_model::DueCardsQuery;
use ranki_model::EffectiveDeck;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;

use crate::Collection;
use crate::anki;
use crate::col::col_stamp;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::fnv_hash;
use crate::conn::invalid;
use crate::ids::ColStamp;
use crate::ops::search;
use crate::records;

const FIRST_POSITION: i32 = -100_000;

struct TermQuery {
    query: search::SearchQuery,
    limit: u32,
    order: FilteredOrder,
}

struct Candidate {
    id: Id,
    modified: i64,
    note_id: Id,
    ordinal: i64,
    due: i64,
    interval: i64,
    lapses: i64,
    last_review: i64,
    random: i64,
    data: String,
    retrievability: Option<f32>,
    original_due: i64,
    relative_overdueness: f32,
}

impl Candidate {
    const fn due_key(&self, today: i64, now: i64) -> i64 {
        if self.due > 1_000_000_000 {
            self.due
        } else {
            self.due
                .saturating_sub(today)
                .saturating_mul(86_400)
                .saturating_add(now)
        }
    }

    const fn effective_due(&self) -> i64 {
        if self.original_due != 0 {
            self.original_due
        } else {
            self.due
        }
    }

    fn fill_retrievability(&mut self, clock: FilteredClock) {
        if !clock.fsrs_enabled {
            return;
        }
        let due = self.effective_due();
        self.retrievability = ranki_core::card_retrievability(
            ranki_core::RetrievabilityQuery::new(
                &self.data,
                ranki_core::CardStamp::new(due, self.interval),
                ranki_core::RetrievabilityClock::new(clock.today, clock.now),
            ),
        );
    }

    fn fill_relative_overdueness(&mut self, clock: FilteredClock) {
        let due = self.effective_due();
        self.relative_overdueness = ranki_core::card_relative_retrievability(
            ranki_core::RetrievabilityQuery::new(
                &self.data,
                ranki_core::CardStamp::new(due, self.interval),
                ranki_core::RetrievabilityClock::new(clock.today, clock.now),
            ),
        );
    }
}

#[derive(Clone, Copy)]
struct FilteredClock {
    today: i64,
    now: i64,
    fsrs_enabled: bool,
}

struct GatherJob<'a> {
    query: &'a search::SearchQuery,
    limit: u32,
    order: FilteredOrder,
    clock: FilteredClock,
}

impl GatherJob<'_> {
    fn execute(&self, conn: &Connection) -> Result<Vec<Id>, StoreError> {
        let mut candidates = load_candidates(conn, self.query)?;
        rank_candidates(&mut candidates, self.order, self.clock);
        sort_candidates(&mut candidates, self);
        candidates.truncate(usize::try_from(self.limit).unwrap_or(usize::MAX));
        Ok(candidates
            .into_iter()
            .map(|candidate| candidate.id)
            .collect())
    }
}

fn load_candidates(
    conn: &Connection,
    query: &search::SearchQuery,
) -> Result<Vec<Candidate>, StoreError> {
    let sql = format!(
        "SELECT c.id, c.mod, c.nid, c.ord, c.due, c.ivl, c.lapses, \
         (SELECT COALESCE(MAX(id), 0) FROM revlog WHERE cid = c.id), random(), \
         c.data, c.odue \
         FROM cards c JOIN notes n ON n.id = c.nid WHERE {}",
        query.clause
    );
    let mut statement = conn.prepare(&sql).map_err(backend)?;
    let rows = statement
        .query_map(params_from_iter(query.params.iter()), |row| {
            Ok(Candidate {
                id: row.get(0)?,
                modified: row.get(1)?,
                note_id: row.get(2)?,
                ordinal: row.get(3)?,
                due: row.get(4)?,
                interval: row.get(5)?,
                lapses: row.get(6)?,
                last_review: row.get(7)?,
                random: row.get(8)?,
                data: row.get(9)?,
                retrievability: None,
                original_due: row.get(10)?,
                relative_overdueness: 0.0,
            })
        })
        .map_err(backend)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(backend)
}

fn rank_candidates(
    candidates: &mut [Candidate],
    order: FilteredOrder,
    clock: FilteredClock,
) {
    match order {
        FilteredOrder::RelativeOverdueness => {
            fill_relative_overdueness(candidates, clock);
        }
        FilteredOrder::RetrievabilityAscending
        | FilteredOrder::RetrievabilityDescending => {
            fill_retrievability(candidates, clock);
        }
        FilteredOrder::OldestReviewedFirst
        | FilteredOrder::Random
        | FilteredOrder::IntervalsAscending
        | FilteredOrder::IntervalsDescending
        | FilteredOrder::Lapses
        | FilteredOrder::Added
        | FilteredOrder::Due
        | FilteredOrder::ReverseAdded => {}
    }
}

fn fill_retrievability(candidates: &mut [Candidate], clock: FilteredClock) {
    for candidate in candidates {
        candidate.fill_retrievability(clock);
    }
}

fn fill_relative_overdueness(
    candidates: &mut [Candidate],
    clock: FilteredClock,
) {
    for candidate in candidates {
        candidate.fill_relative_overdueness(clock);
    }
}

fn sort_candidates(candidates: &mut [Candidate], job: &GatherJob<'_>) {
    let order = job.order;
    let today = job.clock.today;
    let now = job.clock.now;
    let fsrs_enabled = job.clock.fsrs_enabled;
    candidates.sort_by(|left, right| {
        let primary = match order {
            FilteredOrder::OldestReviewedFirst => {
                left.last_review.cmp(&right.last_review)
            }
            FilteredOrder::Random => left.random.cmp(&right.random),
            FilteredOrder::IntervalsAscending => {
                left.interval.cmp(&right.interval)
            }
            FilteredOrder::IntervalsDescending => {
                right.interval.cmp(&left.interval)
            }
            FilteredOrder::Lapses => right.lapses.cmp(&left.lapses),
            FilteredOrder::Added => left
                .note_id
                .cmp(&right.note_id)
                .then_with(|| left.ordinal.cmp(&right.ordinal)),
            FilteredOrder::ReverseAdded => right
                .note_id
                // Anki falls back to random for retrievability orders when FSRS is off; missing memory state sorts first ascending, last descending.
                .cmp(&left.note_id)
                .then_with(|| left.ordinal.cmp(&right.ordinal)),
            FilteredOrder::Due => left
                .due_key(today, now)
                .cmp(&right.due_key(today, now))
                .then_with(|| left.ordinal.cmp(&right.ordinal)),
            FilteredOrder::RetrievabilityAscending if fsrs_enabled => left
                .retrievability
                .partial_cmp(&right.retrievability)
                .unwrap_or(Ordering::Equal),
            FilteredOrder::RetrievabilityDescending if fsrs_enabled => right
                .retrievability
                .partial_cmp(&left.retrievability)
                .unwrap_or(Ordering::Equal),
            FilteredOrder::RetrievabilityAscending
            | FilteredOrder::RetrievabilityDescending => {
                left.random.cmp(&right.random)
            }
            FilteredOrder::RelativeOverdueness => left
                .relative_overdueness
                .partial_cmp(&right.relative_overdueness)
                .unwrap_or(Ordering::Equal),
        };
        primary.then_with(|| {
            fnv_hash(left.id, left.modified)
                .cmp(&fnv_hash(right.id, right.modified))
        })
    });
}

struct FilteredWriter<'a> {
    conn: &'a Connection,
    stamp: &'a ColStamp,
    deck_id: Id,
    reschedule: bool,
    position: i32,
    moved: usize,
}

impl FilteredWriter<'_> {
    fn place_all(&mut self, ids: Vec<Id>) -> Result<(), StoreError> {
        for card_id in ids {
            self.place(card_id)?;
        }
        Ok(())
    }

    fn place(&mut self, card_id: Id) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE cards SET odue = due, odid = did, \
                 queue = CASE WHEN ?3 THEN queue ELSE 2 END, \
                 due = CASE WHEN due > 0 THEN ?2 ELSE due END, \
                 did = ?1, mod = ?4, usn = -1 WHERE id = ?5",
                params![
                    self.deck_id,
                    self.position,
                    self.reschedule,
                    self.stamp.now_secs,
                    card_id
                ],
            )
            .map_err(backend)?;
        self.position = self.position.saturating_add(1);
        self.moved = self.moved.saturating_add(1);
        Ok(())
    }
}

impl Collection {
    pub fn filtered_deck(
        &self,
        deck_id: Id,
    ) -> Result<Option<FilteredDeck>, StoreError> {
        Ok(self
            .effective_decks()?
            .into_iter()
            .find(|deck| deck.id == deck_id)
            .and_then(|deck| deck.filtered))
    }

    fn write_filtered_definition(
        &self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<(), StoreError> {
        let mut effective = self.effective_deck(deck_id)?;
        apply_definition(&mut effective, definition);
        self.write_deck(&effective)
    }

    pub fn create_filtered_deck(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
    ) -> Result<(Id, usize), StoreError> {
        let deck = self.create_deck(name)?;
        self.write_filtered_definition(deck.id, definition)?;
        let count = self.rebuild_filtered_deck(deck.id)?;
        if count == 0 {
            self.remove_deck(deck.id)?;
            return Err(invalid("the search returned no cards"));
        }
        Ok((deck.id, count))
    }

    pub fn create_filtered_deck_allowing_empty(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
    ) -> Result<(Id, usize), StoreError> {
        let deck = self.create_deck(name)?;
        self.write_filtered_definition(deck.id, definition)?;
        let count = self.rebuild_filtered_deck(deck.id)?;
        Ok((deck.id, count))
    }

    pub fn update_filtered_deck(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<usize, StoreError> {
        let original = self.effective_deck(deck_id)?.filtered;
        self.write_filtered_definition(deck_id, definition)?;
        let count = self.rebuild_filtered_deck(deck_id)?;
        if count == 0 {
            self.restore_definition(deck_id, original)?;
            return Err(invalid("the search returned no cards"));
        }
        Ok(count)
    }

    pub fn update_filtered_deck_allowing_empty(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<usize, StoreError> {
        self.write_filtered_definition(deck_id, definition)?;
        self.rebuild_filtered_deck(deck_id)
    }

    fn restore_definition(
        &mut self,
        deck_id: Id,
        original_definition: Option<FilteredDeck>,
    ) -> Result<(), StoreError> {
        let Some(restore) = original_definition else {
            return Err(invalid("not a filtered deck"));
        };
        let mut restored = self.effective_deck(deck_id)?;
        apply_definition(&mut restored, &restore);
        self.write_deck(&restored)?;
        let _ = self.rebuild_filtered_deck(deck_id)?;
        Ok(())
    }

    pub fn rebuild_filtered_deck(
        &mut self,
        deck_id: Id,
    ) -> Result<usize, StoreError> {
        let deck = self.effective_deck(deck_id)?;
        let Some(definition) = deck.filtered else {
            return Err(invalid("not a filtered deck"));
        };
        let now = anki::now_secs()?;
        let today = i64::from(self.timing(now)?.days_elapsed);
        let filtered_ids = self.filtered_deck_ids()?;
        let queries = self.term_queries(&definition, &filtered_ids)?;
        let clock = FilteredClock {
            today,
            now,
            fsrs_enabled: self.fsrs_enabled()?,
        };
        let stamp = col_stamp(&records::read_col(&self.conn)?)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = return_cards(&transaction, deck_id, &stamp)?;
        let mut writer = FilteredWriter {
            conn: &transaction,
            stamp: &stamp,
            deck_id,
            reschedule: definition.reschedule,
            position: FIRST_POSITION,
            moved: 0,
        };
        for term in queries {
            let job = GatherJob {
                query: &term.query,
                limit: term.limit,
                order: term.order,
                clock,
            };
            let ids = job.execute(&transaction)?;
            writer.place_all(ids)?;
        }
        let moved = writer.moved;
        update_col(&transaction, false)?;
        transaction.commit().map_err(backend)?;
        Ok(moved)
    }

    pub fn empty_filtered_deck(
        &mut self,
        deck_id: Id,
    ) -> Result<usize, StoreError> {
        if self.effective_deck(deck_id)?.filtered.is_none() {
            return Err(invalid("not a filtered deck"));
        }
        let stamp = col_stamp(&records::read_col(&self.conn)?)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let returned = return_cards(&transaction, deck_id, &stamp)?;
        // Caches key on col.mod, so a committed card move must bump it.
        update_col(&transaction, false)?;
        transaction.commit().map_err(backend)?;
        Ok(returned)
    }

    pub fn filtered_due_cards(
        &self,
        query: DueCardsQuery,
        now_secs: i64,
    ) -> Result<Vec<ranki_model::Card>, StoreError> {
        let Some(deck_id) = query.deck_id else {
            return Ok(Vec::new());
        };
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
        let limit = i64::try_from(query.limit).unwrap_or(i64::MAX);
        let mut statement = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM cards \
                     WHERE did = ?1 AND (queue IN (0, 2, 3) \
                     OR (queue IN (1, 4) AND due <= ?2)) \
                     ORDER BY due, ord, id LIMIT ?3",
                records::CARD_COLUMNS
            ))
            .map_err(backend)?;
        let rows = statement
            .query_map(
                params![deck_id, learn_cutoff, limit],
                records::card_from_row,
            )
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn term_queries(
        &self,
        definition: &FilteredDeck,
        filtered_ids: &[Id],
    ) -> Result<Vec<TermQuery>, StoreError> {
        let mut queries = Vec::new();
        let results = definition
            .terms
            .iter()
            .take(2)
            .map(|term| self.term_query(term, filtered_ids));
        for result in results {
            queries.extend(result?);
        }
        Ok(queries)
    }

    fn term_query(
        &self,
        term: &FilteredSearchTerm,
        filtered_ids: &[Id],
    ) -> Result<Option<TermQuery>, StoreError> {
        if term.limit == 0 {
            return Ok(None);
        }
        let search::SearchQuery {
            clause: user_clause,
            mut params,
            source,
            ..
        } = self.search_query_timed(&term.search)?;
        let clause = combine_clause(&user_clause, filtered_ids, &mut params);
        Ok(Some(TermQuery {
            query: search::SearchQuery {
                clause,
                params,
                source,
                clock_at: None,
            },
            limit: term.limit,
            order: term.order,
        }))
    }
}

fn combine_clause(
    user_clause: &str,
    filtered_ids: &[Id],
    params: &mut Vec<SqlValue>,
) -> String {
    let mut clause = if user_clause.trim().is_empty() {
        String::from("1 = 1")
    } else {
        format!("({user_clause})")
    };
    clause.push_str(" AND c.queue >= 0");
    if !filtered_ids.is_empty() {
        let list = vec!["?"; filtered_ids.len()].join(", ");
        let _ = write!(clause, " AND c.did NOT IN ({list})");
        params.extend(filtered_ids.iter().map(|id| SqlValue::Integer(*id)));
    }
    clause
}

fn apply_definition(deck: &mut EffectiveDeck, definition: &FilteredDeck) {
    let mut saved = definition.clone();
    for term in &mut saved.terms {
        let trimmed = term.search.trim();
        term.search = if trimmed.is_empty() {
            String::from("deck:*")
        } else {
            trimmed.to_owned()
        };
    }
    deck.kind = DeckKind::Filtered;
    deck.filtered = Some(saved);
    deck.raw_kind = None;
    deck.common.study_collapsed = true;
    deck.common.browser_collapsed = true;
}

impl Collection {
    fn filtered_deck_ids(&self) -> Result<Vec<Id>, StoreError> {
        Ok(self
            .effective_decks()?
            .into_iter()
            .filter(|deck| deck.kind == DeckKind::Filtered)
            .map(|deck| deck.id)
            .collect())
    }
}

fn return_cards(
    conn: &Connection,
    deck_id: Id,
    stamp: &ColStamp,
) -> Result<usize, StoreError> {
    let changed = conn
        .execute(
            "UPDATE cards SET \
             queue = CASE \
               WHEN queue < 0 THEN queue \
               WHEN type = 0 THEN 0 \
               WHEN type = 2 THEN 2 \
               WHEN type IN (1, 3) AND (CASE WHEN odue != 0 THEN odue ELSE due END) > 1000000000 THEN 1 \
               WHEN type IN (1, 3) THEN 3 \
               ELSE queue END, \
             due = CASE WHEN odue != 0 THEN odue ELSE due END, \
             did = odid, odid = 0, odue = 0, \
             mod = ?2, usn = -1 \
             WHERE did = ?1 AND odid != 0",
            params![deck_id, stamp.now_secs],
        )
        .map_err(backend)?;
    Ok(changed)
}

impl Collection {
    fn effective_deck(&self, deck_id: Id) -> Result<EffectiveDeck, StoreError> {
        self.effective_decks()?
            .into_iter()
            .find(|deck| deck.id == deck_id)
            .ok_or_else(|| StoreError::NotFound(format!("deck {deck_id}")))
    }
}
