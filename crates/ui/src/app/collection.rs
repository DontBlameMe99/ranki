use super::{State, ToastKind, View};
use crate::add_card;
use crate::exam;
use crate::tags;

impl State {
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
        if self.view == View::Tags {
            tags::refresh(self);
        }
        if self.view == View::NoteTypes
            && let Ok(counts) = self.store.model_note_counts()
        {
            self.note_types.notes = counts;
            self.note_types.revision = self.note_types.revision.wrapping_add(1);
        }
        if self.exam.deck.is_some() {
            exam::refresh_preview(self);
        }
        if self.browse.queue.pending() == 0 {
            self.settings.loaded = false;
        }
    }
}

pub fn note_collection_change(state: &mut State) {
    state.collection_modified = current_stamp(state);
    state.collection_checked_at = state.clock + 1.0;
}

pub(super) fn current_stamp(state: &State) -> i64 {
    state
        .store
        .collection_modified()
        .unwrap_or(state.collection_modified)
}
