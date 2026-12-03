//! Building, emptying and rebuilding Anki filtered decks.
//!
//! A filtered deck is a saved search, not a view. Anki runs the deck's terms,
//! skips cards that are suspended, buried or already in another filtered deck,
//! keeps at most `limit` of them and moves them into the deck. A moved card
//! keeps its home deck in `odid`, its old due in `odue`, and takes a gathering
//! position as its new due, counting from -100000. Emptying the deck puts every
//! card home and rebuilds its queue from its type.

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
use crate::conn::backend;
use crate::conn::fnv_hash;
use crate::conn::invalid;
use crate::queue;
use crate::records;
use crate::search;

/// The position Anki gives the first card it moves into a filtered deck.
const FIRST_POSITION: i32 = -100_000;

/// One prepared term: the clause, its limit and the order it gathers in.
type TermQuery = (search::SearchQuery, u32, FilteredOrder);

/// One card that matched a filtered deck term.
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
}

impl Candidate {
    /// Anki compares `due` as a day number, except for timestamps.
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
    /// Reads a deck's filtered definition, if it has one.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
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

    /// Creates a filtered deck, fills it and returns its id and card count.
    ///
    /// Anki refuses to create a deck whose search matches nothing, because an
    /// empty filtered deck is almost always a typo. `allow_empty` keeps the
    /// deck anyway, and the deck is removed when it matched nothing.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the name is invalid, a search is not
    /// understood, the search matches nothing and `allow_empty` is false, or
    /// the write fails.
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

    /// Replaces a filtered deck's definition, refills it and returns its count.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is not filtered, a search is not
    /// understood, the search matches nothing and `allow_empty` is false, or
    /// the write fails.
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

    /// Puts every card in a filtered deck back before gathering it again.
    ///
    /// Returns how many cards the deck now holds.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is not filtered, a search is not
    /// understood, or the write fails.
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
        let stamp = col_stamp(&records::read_col(&self.conn)?)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = return_cards(&transaction, deck_id, &stamp)?;
        let mut position = FIRST_POSITION;
        let mut moved: usize = 0;
        for (query, limit, order) in queries {
            let ids = gather(&transaction, &query, limit, order, today, now)?;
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
        transaction.commit().map_err(backend)?;
        Ok(moved)
    }

    /// Returns every card in a filtered deck to its home deck.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is not filtered or the write fails.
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
        transaction.commit().map_err(backend)?;
        Ok(returned)
    }

    /// The cards a filtered deck shows, in gathering order.
    ///
    /// Card positions became the due column, so ordering by it reproduces the
    /// order the deck was built with.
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
        let learn_cutoff =
            now_secs.saturating_add(queue::learn_ahead_secs(&self.conn)?);
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, \
                 reps, lapses, left, odue, odid, flags, data FROM cards \
                 WHERE did = ?1 AND (queue IN (0, 2, 3) \
                 OR (queue IN (1, 4) AND due <= ?2)) \
                 ORDER BY due, ord, id LIMIT ?3",
            )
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

    /// One prepared search per term, already carrying Anki's exclusions.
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
            if !term.order.is_supported() {
                return Err(invalid(format!(
                    "order {} is not supported",
                    term.order.slug()
                )));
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

/// Applies a definition to a deck's effective values.
///
/// Anki trims a search and saves a blank one as `deck:*`, which gathers every
/// card.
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

/// Runs one term and returns the ids to move, in Anki's order.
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
) -> Result<Vec<Id>, StoreError> {
    let sql = format!(
        "SELECT c.id, c.mod, c.nid, c.ord, c.due, c.ivl, c.lapses, \
         (SELECT COALESCE(MAX(id), 0) FROM revlog WHERE cid = c.id), random() \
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
            })
        })
        .map_err(backend)?;
    let mut candidates = Vec::new();
    for row in rows {
        candidates.push(row.map_err(backend)?);
    }
    sort(&mut candidates, order, today, now);
    candidates.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(candidates
        .into_iter()
        .map(|candidate| candidate.id)
        .collect())
}

/// Anki's order clauses, with its `fnvhash(id, mod)` tie-break.
#[expect(
    clippy::too_many_arguments,
    reason = "sorting needs the collected cards, the order and the current day"
)]
fn sort(
    candidates: &mut [Candidate],
    order: FilteredOrder,
    today: i64,
    now: i64,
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
                .cmp(&left.note_id)
                .then_with(|| left.ordinal.cmp(&right.ordinal)),
            FilteredOrder::Due => left
                .due_key(today, now)
                .cmp(&right.due_key(today, now))
                .then_with(|| left.ordinal.cmp(&right.ordinal)),
            // Rejected before gathering; ordered by due day defensively.
            FilteredOrder::RetrievabilityAscending
            | FilteredOrder::RetrievabilityDescending
            | FilteredOrder::RelativeOverdueness => {
                left.due_key(today, now).cmp(&right.due_key(today, now))
            }
        };
        primary.then_with(|| {
            fnv_hash(left.id, left.modified)
                .cmp(&fnv_hash(right.id, right.modified))
        })
    });
}

/// Moves one card into a filtered deck at `position`.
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

/// Returns every card in a filtered deck to its home deck.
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

/// Reads one effective deck, or fails when it is gone.
impl Collection {
    fn effective_deck(&self, deck_id: Id) -> Result<EffectiveDeck, StoreError> {
        self.effective_decks()?
            .into_iter()
            .find(|deck| deck.id == deck_id)
            .ok_or_else(|| StoreError::NotFound(format!("deck {deck_id}")))
    }
}

#[cfg(test)]
mod tests {
    use super::Candidate;
    use super::FilteredOrder;
    use super::sort;
    use crate::conn::fnv_hash;
    use ranki_model::Id;

    fn candidate(id: Id) -> Candidate {
        Candidate {
            id,
            modified: 0,
            note_id: id,
            ordinal: 0,
            due: 0,
            interval: 0,
            lapses: 0,
            last_review: 0,
            random: 0,
        }
    }

    /// The FNV-1a of the native bytes of both ids, wrapped into a signed i64,
    /// which is how Anki compares the result in SQLite.
    #[test]
    fn fnvhash_matches_ankis_tie_break() {
        assert_eq!(fnv_hash(1, 0), 4_116_863_941_369_023_524);
        assert_eq!(fnv_hash(7, 1_700_000_000), -1_321_848_775_924_418_235);
        assert_ne!(fnv_hash(7, 1), fnv_hash(7, 2));
    }

    #[test]
    fn due_order_compares_days_and_timestamps_on_one_scale() {
        let today = 100_i64;
        let now = 1_600_000_000_i64;
        let mut early = candidate(1);
        early.due = 90;
        let mut late = candidate(2);
        late.due = 95;
        let mut at_now = candidate(3);
        at_now.due = now;
        let mut cards = vec![late, at_now, early];
        sort(&mut cards, FilteredOrder::Due, today, now);
        let ids: Vec<Id> = cards.into_iter().map(|card| card.id).collect();
        assert_eq!(ids, [1, 2, 3]);
    }

    #[test]
    fn ties_fall_back_to_the_hash_of_id_and_modification() {
        let mut cards = vec![candidate(1), candidate(2), candidate(3)];
        sort(&mut cards, FilteredOrder::Lapses, 0, 0);
        let once: Vec<Id> = cards.iter().map(|card| card.id).collect();
        let mut again = vec![candidate(3), candidate(2), candidate(1)];
        sort(&mut again, FilteredOrder::Lapses, 0, 0);
        assert_eq!(once, again.iter().map(|card| card.id).collect::<Vec<_>>());
    }
}
