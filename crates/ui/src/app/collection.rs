//! The cached collection: its modification stamp and its reload.

use rune::Tx;

use super::{Confirmation, State, ToastKind, UiAction, View};
use crate::{add_card, deck_options, review};

impl State {
    /// Caches the collection's decks and note models, and drops screen caches
    /// that depend on them.
    pub fn reload_collection(&mut self) {
        match self.store.decks() {
            Ok(decks) => self.decks = decks,
            Err(error) => self.toast(ToastKind::Error, error.to_string()),
        }
        match self.store.models() {
            Ok(models) => self.models = models,
            Err(error) => self.toast(ToastKind::Error, error.to_string()),
        }
        add_card::sync_model_index(self);
        note_collection_change(self);
        self.decks_ui.mark_stale();
        self.statistics.mark_stale();
        self.browse.mark_stale();
        // While writes are owed, the settings cache holds their optimistic
        // values. Clearing it would let the next poll reload pre-write
        // values and build later edits on them.
        if self.browse.queue.pending() == 0 {
            self.settings.loaded = false;
        }
    }
}

/// Refreshes the cached stamp after a local write and delays the next check.
pub fn note_collection_change(state: &mut State) {
    state.collection_modified = current_stamp(state);
    state.collection_checked_at = state.clock + 1.0;
}

/// The store's modification stamp, falling back to the cached one.
pub(super) fn current_stamp(state: &State) -> i64 {
    state
        .store
        .collection_modified()
        .unwrap_or(state.collection_modified)
}

/// Starts a collection reload, asking first when a session is in progress.
pub fn request_reload(state: &mut State, tx: &mut Tx) {
    if state.import_running {
        state.toast(
            ToastKind::Error,
            "Import in progress. Wait for it to finish before reloading.",
        );
        return;
    }
    if state.confirmation.is_some() {
        return;
    }
    if state.review.current.is_some() || state.review.answered > 0 {
        state.confirmation = Some(Confirmation::Reload);
    } else {
        confirmed_reload(state, tx);
    }
}

/// Clears the session and all open screens before loading the collection.
pub(super) fn confirmed_reload(state: &mut State, tx: &mut Tx) {
    state.confirmation = None;
    if state.import_running {
        state.toast(
            ToastKind::Error,
            "Import in progress. Wait for it to finish before reloading.",
        );
        return;
    }
    review::end_store_session(state);
    add_card::handle(state, UiAction::CancelAdd, tx);
    state.deck_options = deck_options::State::default();
    state.review = review::State::default();
    state.view = View::Decks;
    state.previous_view = View::Decks;
    state.reload_collection();
    tx.instant();
}
