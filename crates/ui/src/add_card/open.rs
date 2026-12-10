//! Form lifecycle: the collection session, loading a note, and clearing.

use ranki_model::{Id, NoteModel, StockModelKind};
use rune::Tx;

use crate::app::{State as AppState, ToastKind, View};

use super::fields::reset_fields;
use super::note_types::note_tabs;
use super::preview::update_preview;

/// Holds the collection connection open for one visit to the form.
fn begin_session(state: &mut AppState) {
    if state.add.session_active {
        return;
    }
    match state.store.begin_session() {
        Ok(()) => state.add.session_active = true,
        Err(error) => state.toast(
            ToastKind::Error,
            format!("Could not start card session: {error}"),
        ),
    }
}

/// Releases the form's session so later store calls open per call.
pub fn end_session(state: &mut AppState) {
    if !state.add.session_active {
        return;
    }
    state.add.session_active = false;
    state.store.end_session();
}

/// Focuses the first field shown by the form.
fn focus_first_field(state: &mut AppState) {
    let fields = &mut state.add.fields;
    for field in fields.iter_mut() {
        field.focused = false;
    }
    let first = if state
        .models
        .get(state.add.model_index)
        .is_some_and(NoteModel::is_image_occlusion)
    {
        2
    } else {
        0
    };
    let index = if fields.len() > first { first } else { 0 };
    if let Some(field) = fields.get_mut(index) {
        field.focused = true;
    }
}
/// Lists every stock type, so the form offers each one before it is installed.
pub(super) fn list_stock_models(state: &mut AppState) {
    for kind in StockModelKind::ALL {
        if !state
            .models
            .iter()
            .any(|model| StockModelKind::of(model) == Some(kind))
        {
            state.models.push(kind.definition());
        }
    }
}

/// Caches every tag in the collection, so the tag field can suggest them.
fn load_known_tags(state: &mut AppState) {
    if let Ok(tags) = state.store.tags() {
        state.add.known_tags = tags;
    }
}

/// Refreshes the cached options for the form and seeds its fields.
pub fn refresh(state: &mut AppState) {
    begin_session(state);
    refresh_with(state, true);
}
fn stock_tab_index(
    models: &[NoteModel],
    tabs: &[(String, usize)],
    kind: StockModelKind,
) -> Option<usize> {
    tabs.iter()
        .find(|(_, index)| {
            models.get(*index).is_some_and(|model| {
                model.id > 0 && StockModelKind::of(model) == Some(kind)
            })
        })
        .map(|(_, index)| *index)
}

/// Re-resolves `model_index` from the recorded model id.
///
/// A collection reload replaces `models` wholesale. Without this the
/// stored index can name a different note type after a deletion, and
/// typed text would save under that type. A deleted model falls back to
/// the first tab with its carried text dropped. A stock placeholder
/// whose real model was just installed is adopted by kind instead.
pub fn sync_model_index(state: &mut AppState) {
    if state.add.edit.is_some() {
        return;
    }
    let tabs = note_tabs(&state.models);
    if let Some(id) = state.add.model_id {
        if let Some((_, index)) = tabs.iter().find(|(_, index)| {
            state.models.get(*index).is_some_and(|model| model.id == id)
        }) {
            state.add.model_index = *index;
            return;
        }
        let adopted = state
            .models
            .get(state.add.model_index)
            .and_then(StockModelKind::of)
            .and_then(|kind| stock_tab_index(&state.models, &tabs, kind));
        if let Some(index) = adopted {
            state.add.model_index = index;
            state.add.model_id = state.models.get(index).map(|model| model.id);
            return;
        }
        if let Some((_, index)) = tabs.first() {
            state.add.model_index = *index;
            state.add.model_id = state.models.get(*index).map(|model| model.id);
            state.add.fields.clear();
        }
        return;
    }
    if tabs
        .iter()
        .any(|(_, index)| *index == state.add.model_index)
    {
        state.add.model_id = state
            .models
            .get(state.add.model_index)
            .map(|model| model.id);
    } else if let Some((_, index)) = tabs.first() {
        state.add.model_index = *index;
        state.add.model_id = state.models.get(*index).map(|model| model.id);
    }
}

pub(super) fn refresh_with(state: &mut AppState, select_first: bool) {
    list_stock_models(state);
    // Keep a restored model tab; otherwise open on the first tab.
    if select_first {
        sync_model_index(state);
    }
    // The deck the last card went to wins, then the deck picked on the decks
    // screen, then the first one. A remembered deck that was deleted, or one
    // this collection does not have, is skipped.
    if state.add.deck_id.is_none() {
        state.add.deck_id = state
            .options
            .ui_state
            .add_card_deck
            .filter(|id| state.decks.iter().any(|deck| deck.id == *id))
            .or_else(|| {
                state
                    .selected
                    .filter(|id| state.decks.iter().any(|deck| deck.id == *id))
            })
            .or_else(|| state.decks.first().map(|deck| deck.id));
    }
    load_known_tags(state);
    reset_fields(state);
    update_preview(state);
}

/// Loads an existing note into the add/edit form.
#[expect(
    clippy::too_many_arguments,
    reason = "module contract fixed by app.rs"
)]
pub fn edit_note(state: &mut AppState, card_id: Id, note_id: Id, tx: &mut Tx) {
    if load_note(state, card_id, note_id) {
        tx.instant();
    }
}

/// Loads an existing note into the form without asking for a frame.
///
/// Returns whether the note reached the form.
pub fn load_note(state: &mut AppState, card_id: Id, note_id: Id) -> bool {
    let Ok(Some(card)) = state.store.card(card_id) else {
        state.toast(ToastKind::Error, "Could not load card");
        return false;
    };
    let Ok(Some(note)) = state.store.note(note_id) else {
        state.toast(ToastKind::Error, "Could not load note");
        return false;
    };
    list_stock_models(state);
    let Some(index) = state
        .models
        .iter()
        .position(|model| model.id == note.model_id)
    else {
        state
            .toast(ToastKind::Error, "This note type is not in the collection");
        return false;
    };
    discard(state);
    begin_session(state);
    load_known_tags(state);
    state.add.edit = Some((card_id, note_id));
    state.add.model_index = index;
    state.add.model_id = Some(note.model_id);
    state.add.deck_id = Some(card.deck_id);
    state.add.tag_chips.clone_from(&note.tags);
    state.add.tags.replace_text(String::new());
    // The form returns to the screen the edit came from: the study session
    // when the card is edited while studying, otherwise Browse.
    let origin = if state.view == View::Review {
        View::Review
    } else {
        View::Browse
    };
    state.add.edit_return = Some(origin);
    state.previous_view = origin;
    state.sound.stop();
    state.view = View::AddCard;
    reset_fields(state);
    state.add.loaded_syntax = Some(state.options.math_syntax);
    state.add.loaded_fields =
        ranki_math::to_editor(state.options.math_syntax, &note.fields);
    for (field, loaded) in state
        .add
        .fields
        .iter_mut()
        .zip(state.add.loaded_fields.iter())
    {
        field.replace_text(loaded.editor.clone());
        field.set_caret(field.text.len());
    }
    if state
        .models
        .get(index)
        .is_some_and(NoteModel::is_image_occlusion)
    {
        super::occlusion::load(state, &note.fields);
    }
    update_preview(state);
    focus_first_field(state);
    true
}

/// Clears the form and its edit target.
pub(super) fn discard(state: &mut AppState) {
    state.add.edit = None;
    state.add.edit_return = None;
    state.add.deck_picker = false;
    state.add.color_picker = None;
    state.add.link_picker = None;
    state.add.tag_chips.clear();
    state.add.tags.replace_text(String::new());
    state.add.occlusion.clear();
    state.add.errors.clear();
    state.add.loaded_fields.clear();
    state.add.loaded_syntax = None;
    state.add.preview = None;
    state.add.tag_suggestions_dismissed = false;
    state.add.tag_suggestion = 0;
    for field in &mut state.add.fields {
        field.replace_text(String::new());
    }
    reset_fields(state);
    end_session(state);
}

/// Clears the draft after a write, so the next card starts on an empty form.
pub(super) fn reset_draft(state: &mut AppState) {
    discard(state);
    focus_first_field(state);
}
