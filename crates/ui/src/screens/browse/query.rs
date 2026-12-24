use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;

use ranki_core::Store;
use ranki_storage::ReopeningCollection;
use rune::Tx;

use crate::app::{State as AppState, now_secs};

use super::{
    DEBOUNCE, INITIAL_ROWS, PendingResult, QueryResult,
    data::{
        BrowseHit, build_browse_entries, ensure_card_loaded, expand_path,
        load_visible_rows, sort_browse_cards,
    },
};

pub(super) fn schedule_refresh(state: &mut AppState, tx: &mut Tx) {
    let due = state.clock + DEBOUNCE;
    state.browse.generation = state.browse.generation.wrapping_add(1);
    state.browse.in_flight = None;
    state.browse.query_due = Some(due);
    state.browse.loading = true;
    state.browse.error = None;
    tx.wake_at(due);
}

pub(super) fn refresh_browse(state: &mut AppState) {
    state.ui_browse_query_refresh_browse();
}

pub(super) fn dispatch_query(state: &mut AppState) {
    let generation = state.browse.generation;
    let query = state.browse.search.text.clone();
    let modified = state.collection_modified;
    state.browse.in_flight = Some(generation);
    #[cfg(test)]
    {
        state.browse.dispatches = state.browse.dispatches.saturating_add(1);
    }
    let slot = Arc::clone(&state.browse.result);
    let collection = state.options.paths.collection.clone();
    let worker_query = query.clone();
    let spawned = thread::Builder::new()
        .name(String::from("ranki-browse"))
        .spawn(move || {
            let store = ReopeningCollection::new(&collection);
            let result = store
                .browse_cards(&worker_query)
                .map_err(|error| error.to_string());
            publish(
                &slot,
                QueryResult {
                    generation,
                    query: worker_query,
                    modified,
                    result,
                },
            );
        });
    if spawned.is_err() {
        state.browse.in_flight = None;
        let result = state
            .store
            .browse_cards(&query)
            .map_err(|error| error.to_string());
        apply_query(
            state,
            generation,
            QueryResult {
                generation,
                query,
                modified,
                result,
            },
        );
    }
}

fn publish(slot: &PendingResult, payload: QueryResult) {
    let Ok(mut guard) = slot.lock() else {
        return;
    };
    let generation = payload.generation;
    if guard
        .as_ref()
        .is_none_or(|current| current.generation <= generation)
    {
        *guard = Some(payload);
    }
}

pub(super) fn poll(state: &mut AppState) -> bool {
    let received = state
        .browse
        .result
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some(result) = received else {
        return false;
    };
    let generation = result.generation;
    if generation != state.browse.generation {
        return false;
    }
    if state.browse.in_flight == Some(generation) {
        state.browse.in_flight = None;
    }
    apply_query(state, generation, result);
    true
}

#[cfg(test)]
pub fn queue_result(state: &AppState, payload: QueryResult) {
    publish(&state.browse.result, payload);
}

fn clear_browse_results(state: &mut AppState, clear_expanded: bool) {
    state.ui_browse_query_clear_browse_results(clear_expanded);
}

fn apply_query(state: &mut AppState, generation: u64, payload: QueryResult) {
    state.ui_browse_query_apply_query(generation, payload);
}

fn reveal_selected_card(state: &mut AppState) {
    state.ui_browse_query_reveal_selected_card();
}

pub(super) fn rebuild_browse_entries(state: &mut AppState) {
    state.ui_browse_query_rebuild_browse_entries();
}

impl AppState {
    fn ui_browse_query_apply_query(
        &mut self,
        generation: u64,
        payload: QueryResult,
    ) {
        let QueryResult {
            query,
            modified,
            result,
            ..
        } = payload;
        let query_changed =
            self.browse.last_query.as_deref() != Some(query.as_str());
        if query_changed {
            self.browse.last_query = Some(query.clone());
        }

        let mut matches = match result {
            Ok(found) => found,
            Err(error) => {
                clear_browse_results(self, query_changed);
                self.browse.error =
                    Some(format!("Could not search cards: {error}"));
                self.browse.query = Some(query);
                self.browse.modified = Some(modified);
                return;
            }
        };
        sort_browse_cards(
            &mut matches,
            self.browse.sort,
            self.browse.sort_descending,
        );
        let paths = self
            .decks
            .iter()
            .map(|deck| (deck.id, deck.name.clone()))
            .collect::<HashMap<_, _>>();
        let hits = matches
            .into_iter()
            .map(|card| BrowseHit {
                card_id: card.card_id,
                deck_path: paths
                    .get(&card.deck_id)
                    .cloned()
                    .unwrap_or_else(|| format!("Deck {}", card.deck_id)),
                sort_field: card.sort_field.clone(),
                due_key: card.due_key,
                interval: card.interval,
                reps: card.reps,
            })
            .collect::<Vec<_>>();

        let found = hits.iter().map(|hit| hit.card_id).collect::<HashSet<_>>();
        self.browse.selection.retain(|id| found.contains(id));
        let sourced = self.browse.selection.primary().is_some();
        if !sourced && let Some(first) = hits.first() {
            self.browse.selection.select(first.card_id);
        }
        self.browse.set_selecting(
            self.browse.selecting()
                && sourced
                && !self.browse.selection.is_empty(),
        );
        self.browse.hits = hits;
        if query_changed {
            self.browse.expanded.clear();
            reveal_selected_card(self);
        }
        self.browse.rows.clear();
        self.browse.visible = 0..0;
        rebuild_browse_entries(self);
        self.browse.error = None;
        let _ = load_visible_rows(self, 0..INITIAL_ROWS);
        if let Some(id) = self.browse.selection.primary() {
            let _ = ensure_card_loaded(self, *id);
        }
        if self.browse.generation != generation {
            return;
        }
        self.browse.query = Some(query);
        self.browse.modified = Some(modified);
        self.browse.loading = false;
    }

    fn ui_browse_query_clear_browse_results(&mut self, clear_expanded: bool) {
        self.browse.hits.clear();
        self.browse.entries.clear();
        self.browse.rows.clear();
        if clear_expanded {
            self.browse.expanded.clear();
        }
        self.browse.set_selecting(false);
        self.browse.selection.clear();
        self.browse.loading = false;
    }

    pub(super) fn ui_browse_query_rebuild_browse_entries(&mut self) {
        self.browse.entries = build_browse_entries(
            &self.browse.hits,
            &self.browse.expanded,
            &self.decks,
        );
        self.browse.revision = self.browse.revision.wrapping_add(1);
    }

    pub(super) fn ui_browse_query_refresh_browse(&mut self) {
        let generation = self.browse.generation;
        let query = self.browse.search.text.clone();
        self.browse.menu = None;
        let today = super::current_day(self, now_secs());
        if self.browse.day == 0 {
            self.browse.day = today;
        } else if today != self.browse.day {
            self.browse.day = today;
            self.browse.modified = None;
        }
        if self.browse.query.as_deref() == Some(query.as_str())
            && self.browse.modified == Some(self.collection_modified)
        {
            self.browse.loading = false;
            return;
        }
        let result = self.store.browse_cards(&query).map_err(|e| e.to_string());
        apply_query(
            self,
            generation,
            QueryResult {
                generation,
                query,
                modified: self.collection_modified,
                result,
            },
        );
    }

    fn ui_browse_query_reveal_selected_card(&mut self) {
        let Some(path) = self.browse.selection.primary().and_then(|id| {
            self.browse
                .hits
                .iter()
                .find(|hit| hit.card_id == *id)
                .map(|hit| hit.deck_path.clone())
        }) else {
            return;
        };
        expand_path(&mut self.browse.expanded, &path);
    }
}
