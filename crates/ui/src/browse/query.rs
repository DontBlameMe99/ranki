//! Browse queries: the debounced worker read and the result it publishes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;

use ranki_model::Store;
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

/// Restarts the debounce so one query runs after the last search edit.
pub(super) fn schedule_refresh(state: &mut AppState, tx: &mut Tx) {
    let due = state.clock + DEBOUNCE;
    state.browse.generation = state.browse.generation.wrapping_add(1);
    state.browse.in_flight = None;
    state.browse.query_due = Some(due);
    state.browse.loading = true;
    state.browse.error = None;
    tx.wake_at(due);
}

/// Reads the current query on the UI thread, skipping a result that is cached.
pub(super) fn refresh_browse(state: &mut AppState) {
    let generation = state.browse.generation;
    let query = state.browse.search.text.clone();
    state.browse.menu = None;
    let today = super::current_day(state, now_secs());
    if state.browse.day == 0 {
        state.browse.day = today;
    } else if today != state.browse.day {
        state.browse.day = today;
        state.browse.modified = None;
    }
    if state.browse.query.as_deref() == Some(query.as_str())
        && state.browse.modified == Some(state.collection_modified)
    {
        state.browse.loading = false;
        return;
    }
    let result = state.store.browse_cards(&query).map_err(|e| e.to_string());
    apply_query(
        state,
        generation,
        QueryResult {
            generation,
            query,
            modified: state.collection_modified,
            result,
        },
    );
}

/// Starts one worker read on the debounced path. The store is opened inside the
/// worker and dropped as soon as the call returns, so no connection is held
/// while the window is idle.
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

/// Commits a finished worker result on the UI thread, if it is still current.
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

fn apply_query(state: &mut AppState, generation: u64, payload: QueryResult) {
    let QueryResult {
        query,
        modified,
        result,
        ..
    } = payload;
    let query_changed =
        state.browse.last_query.as_deref() != Some(query.as_str());
    if query_changed {
        state.browse.last_query = Some(query.clone());
    }

    let mut matches = match result {
        Ok(found) => found,
        Err(error) => {
            state.browse.hits.clear();
            state.browse.entries.clear();
            state.browse.rows.clear();
            if query_changed {
                state.browse.expanded.clear();
            }
            state.browse.selecting = false;
            state.browse.selection.clear();
            state.browse.error =
                Some(format!("Could not search cards: {error}"));
            // Cache the failed pair the way the success path does. Clearing
            // it would make needs_query true again next tick and redispatch
            // the same failing query forever.
            state.browse.query = Some(query);
            state.browse.modified = Some(modified);
            state.browse.loading = false;
            return;
        }
    };
    sort_browse_cards(
        &mut matches,
        state.browse.sort,
        state.browse.sort_descending,
    );
    let paths = state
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
    state.browse.selection.retain(|id| found.contains(id));
    let sourced = state.browse.selection.primary().is_some();
    if !sourced && let Some(first) = hits.first() {
        state.browse.selection.select(first.card_id);
    }
    state.browse.selecting &= sourced && !state.browse.selection.is_empty();
    state.browse.hits = hits;
    if query_changed {
        state.browse.expanded.clear();
        reveal_selected_card(state);
    }
    state.browse.rows.clear();
    state.browse.visible = 0..0;
    rebuild_browse_entries(state);
    state.browse.error = None;
    let _ = load_visible_rows(state, 0..INITIAL_ROWS);
    if let Some(id) = state.browse.selection.primary() {
        let _ = ensure_card_loaded(state, *id);
    }
    if state.browse.generation != generation {
        return;
    }
    state.browse.query = Some(query);
    state.browse.modified = Some(modified);
    state.browse.loading = false;
}

/// Opens the decks above the selected card, so its row is in the table.
fn reveal_selected_card(state: &mut AppState) {
    let Some(path) = state.browse.selection.primary().and_then(|id| {
        state
            .browse
            .hits
            .iter()
            .find(|hit| hit.card_id == *id)
            .map(|hit| hit.deck_path.clone())
    }) else {
        return;
    };
    expand_path(&mut state.browse.expanded, &path);
}

pub(super) fn rebuild_browse_entries(state: &mut AppState) {
    state.browse.entries = build_browse_entries(
        &state.browse.hits,
        &state.browse.expanded,
        &state.decks,
    );
    state.browse.revision = state.browse.revision.wrapping_add(1);
}
