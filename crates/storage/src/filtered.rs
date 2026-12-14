//! A filtered deck is a saved search that moves cards: home deck in odid, old due in
//! odue, gathering position from -100000 as the new due.

use std::cmp::Ordering;
use std::fmt::Write as _;

use ranki_model::DeckKind;
use ranki_model::EffectiveDeck;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::Id;
use ranki_model::Store as _;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;

use crate::Collection;
use crate::anki;
use crate::col::ColStamp;
use crate::col::col_stamp;
use crate::col::update_col;
use crate::conn::backend;
use crate::conn::fnv_hash;
use crate::conn::invalid;
use crate::records;
use crate::search;

const FIRST_POSITION: i32 = -100_000;

type TermQuery = (search::SearchQuery, u32, FilteredOrder);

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

    #[expect(
        clippy::too_many_arguments,
        reason = "name, definition and the empty-search override are distinct"
    )]
    pub fn create_filtered_deck(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
        allow_empty: bool,
    ) -> Result<(Id, usize), StoreError> {
        let deck = self.create_deck(name)?;
        let mut effective = self.effective_deck(deck.id)?;
        apply_definition(&mut effective, definition);
        self.write_deck(&effective)?;
        let count = self.rebuild_filtered_deck(deck.id)?;
        if count == 0 && !allow_empty {
            self.remove_deck(deck.id)?;
            return Err(invalid("the search returned no cards"));
        }
        Ok((deck.id, count))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "deck, definition and the empty-search override are distinct"
    )]
    pub fn update_filtered_deck(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
        allow_empty: bool,
    ) -> Result<usize, StoreError> {
        let mut effective = self.effective_deck(deck_id)?;
        let original_definition = effective.filtered.clone();
        apply_definition(&mut effective, definition);
        self.write_deck(&effective)?;
        let count = self.rebuild_filtered_deck(deck_id)?;
        if count == 0 && !allow_empty {
            let Some(restore) = original_definition else {
                return Err(invalid("not a filtered deck"));
            };
            let mut restored = self.effective_deck(deck_id)?;
            apply_definition(&mut restored, &restore);
            self.write_deck(&restored)?;
            let _ = self.rebuild_filtered_deck(deck_id)?;
            return Err(invalid("the search returned no cards"));
        }
        Ok(count)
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
        let timing = self.timing(now)?;
        let today = i64::from(timing.days_elapsed);
        let filtered_ids = filtered_deck_ids(self)?;
        let queries = self.term_queries(&definition, &filtered_ids)?;
        let fsrs_enabled = self.fsrs_enabled()?;
        let stamp = col_stamp(&records::read_col(&self.conn)?)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = return_cards(&transaction, deck_id, &stamp)?;
        let mut position = FIRST_POSITION;
        let mut moved: usize = 0;
        for (query, limit, order) in queries {
            let ids = gather(
                &transaction,
                &query,
                limit,
                order,
                today,
                now,
                fsrs_enabled,
            )?;
            for id in ids {
                move_card(
                    &transaction,
                    id,
                    deck_id,
                    position,
                    definition.reschedule,
                    &stamp,
                )?;
                position = position.saturating_add(1);
                moved = moved.saturating_add(1);
            }
        }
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

    #[expect(
        clippy::too_many_arguments,
        reason = "the due query needs the deck, the limit and the current time"
    )]
    pub(crate) fn filtered_due_cards(
        &self,
        deck_id: Id,
        limit: usize,
        now_secs: i64,
    ) -> Result<Vec<ranki_model::Card>, StoreError> {
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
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
                params![
                    deck_id,
                    learn_cutoff,
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                records::card_from_row,
            )
            .map_err(backend)?;
        let mut cards = Vec::new();
        for row in rows {
            cards.push(row.map_err(backend)?);
        }
        Ok(cards)
    }

    fn term_queries(
        &self,
        definition: &FilteredDeck,
        filtered_ids: &[Id],
    ) -> Result<Vec<TermQuery>, StoreError> {
        let mut queries = Vec::new();
        for term in definition.terms.iter().take(2) {
            if term.limit == 0 {
                continue;
            }
            let search::SearchQuery {
                clause: user_clause,
                mut params,
                source,
            } = self.search_query_timed(&term.search)?;
            let mut clause = if user_clause.trim().is_empty() {
                String::from("1 = 1")
            } else {
                format!("({user_clause})")
            };
            clause.push_str(" AND c.queue >= 0");
            if !filtered_ids.is_empty() {
                let list = vec!["?"; filtered_ids.len()].join(", ");
                let _ = write!(clause, " AND c.did NOT IN ({list})");
                params.extend(
                    filtered_ids.iter().map(|id| SqlValue::Integer(*id)),
                );
            }
            queries.push((
                search::SearchQuery {
                    clause,
                    params,
                    source,
                },
                term.limit,
                term.order,
            ));
        }
        Ok(queries)
    }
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

fn filtered_deck_ids(collection: &Collection) -> Result<Vec<Id>, StoreError> {
    Ok(collection
        .effective_decks()?
        .into_iter()
        .filter(|deck| deck.kind == DeckKind::Filtered)
        .map(|deck| deck.id)
        .collect())
}

#[expect(
    clippy::too_many_arguments,
    reason = "a gather needs its clause, limit, order and the current day"
)]
fn gather(
    conn: &Connection,
    query: &search::SearchQuery,
    limit: u32,
    order: FilteredOrder,
    today: i64,
    now: i64,
    fsrs_enabled: bool,
) -> Result<Vec<Id>, StoreError> {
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
    let mut candidates = Vec::new();
    for row in rows {
        candidates.push(row.map_err(backend)?);
    }
    if matches!(
        order,
        FilteredOrder::RetrievabilityAscending
            | FilteredOrder::RetrievabilityDescending
            | FilteredOrder::RelativeOverdueness
    ) {
        for candidate in &mut candidates {
            let due = if candidate.original_due != 0 {
                candidate.original_due
            } else {
                candidate.due
            };
            if order != FilteredOrder::RelativeOverdueness && fsrs_enabled {
                candidate.retrievability = ranki_core::card_retrievability(
                    &candidate.data,
                    due,
                    candidate.interval,
                    today,
                    now,
                );
            }
            if order == FilteredOrder::RelativeOverdueness {
                candidate.relative_overdueness =
                    ranki_core::card_relative_retrievability(
                        &candidate.data,
                        due,
                        candidate.interval,
                        today,
                        now,
                    );
            }
        }
    }
    sort(&mut candidates, order, today, now, fsrs_enabled);
    candidates.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(candidates
        .into_iter()
        .map(|candidate| candidate.id)
        .collect())
}

#[expect(
    clippy::too_many_arguments,
    reason = "sorting needs the collected cards, the order and the current day"
)]
fn sort(
    candidates: &mut [Candidate],
    order: FilteredOrder,
    today: i64,
    now: i64,
    fsrs_enabled: bool,
) {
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

#[expect(
    clippy::too_many_arguments,
    reason = "one card write carries the deck, position, mode and stamp"
)]
fn move_card(
    conn: &Connection,
    card_id: Id,
    deck_id: Id,
    position: i32,
    reschedule: bool,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE cards SET odue = due, odid = did, \
         queue = CASE WHEN ?3 THEN queue ELSE 2 END, \
         due = CASE WHEN due > 0 THEN ?2 ELSE due END, \
         did = ?1, mod = ?4, usn = -1 WHERE id = ?5",
        params![deck_id, position, reschedule, stamp.now_secs, card_id],
    )
    .map_err(backend)?;
    Ok(())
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
