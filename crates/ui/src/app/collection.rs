//! The cached collection: its modification stamp and its reload.

use super::{State, ToastKind};
use crate::add_card;
use crate::exam;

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
        if self.exam.deck.is_some() {
            exam::refresh_preview(self);
        }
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
