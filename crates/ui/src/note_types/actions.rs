//! Note type actions: the draft's edits, the store writes, and the dialogs.

use ranki_model::Id;
use rune::{TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, View};

use super::state::{Create, Draft, Template};

/// Loads the screen: keeps the selection on a stored type and reloads its
/// draft, so entering the screen drops an unsaved edit.
pub fn refresh(state: &mut AppState) {
    let selected = state
        .note_types
        .selected
        .filter(|id| state.models.iter().any(|model| model.id == *id))
        .or_else(|| state.models.first().map(|model| model.id));
    state.note_types.selected = selected;
    state.note_types.draft = selected.and_then(|id| draft_for(state, id));
    state.note_types.error = None;
    state.note_types.revision = state.note_types.revision.wrapping_add(1);
}

fn draft_for(state: &AppState, id: Id) -> Option<Draft> {
    state
        .models
        .iter()
        .find(|model| model.id == id)
        .map(Draft::load)
}

/// Shows one stored type in the editor, dropping the draft of the last one.
pub fn select(state: &mut AppState, id: Id) {
    if state.note_types.selected == Some(id) && state.note_types.draft.is_some()
    {
        return;
    }
    state.note_types.selected = Some(id);
    state.note_types.draft = draft_for(state, id);
    state.note_types.error = None;
}

/// Writes the draft over its stored note type.
pub fn save(state: &mut AppState) {
    let Some(model) = state.note_types.draft.as_ref().map(Draft::model) else {
        return;
    };
    if model.name.is_empty() {
        state.note_types.error = Some(String::from("A note type needs a name"));
        return;
    }
    match state.store.update_model(&model) {
        Ok(()) => {
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Note type saved");
        }
        Err(error) => {
            state.note_types.error =
                Some(format!("Could not save note type: {error}"));
        }
    }
}

/// Drops the draft and reads the stored type again.
pub fn revert(state: &mut AppState) {
    state.reload_collection();
    refresh(state);
    state.toast(ToastKind::Success, "Changes reverted");
}

/// Opens Browse on every card the note type has.
pub fn browse_cards(state: &mut AppState, tx: &mut Tx) {
    let Some(id) = state.note_types.draft.as_ref().map(Draft::id) else {
        return;
    };
    let Some(name) = state
        .models
        .iter()
        .find(|model| model.id == id)
        .map(|model| model.name.clone())
    else {
        return;
    };
    state.browse.search = TextEdit::new(note_type_query(&name));
    state.goto(View::Browse, tx);
}

/// A search that finds the cards of the note type named `name`: the operand
/// quoted, since a name holds spaces, and its own quotes escaped.
fn note_type_query(name: &str) -> String {
    let mut query = String::from("note:\"");
    for character in name.chars() {
        if matches!(character, '"' | '\\') {
            query.push('\\');
        }
        query.push(character);
    }
    query.push('"');
    query
}

/// Adds an empty field under the last one.
pub fn add_field(state: &mut AppState) {
    let Some(draft) = state.note_types.draft.as_mut() else {
        return;
    };
    let name = format!("Field {}", draft.fields.len().saturating_add(1));
    draft.fields.push(TextEdit::new(name));
}

/// Removes one field, keeping the last one a note type needs.
pub fn remove_field(state: &mut AppState, index: usize) {
    let Some(draft) = state.note_types.draft.as_mut() else {
        return;
    };
    if draft.fields.len() > 1 && index < draft.fields.len() {
        let _ = draft.fields.remove(index);
    }
}

/// Adds a card whose front and back show the draft's fields.
pub fn add_card(state: &mut AppState) {
    let Some(draft) = state.note_types.draft.as_mut() else {
        return;
    };
    if draft.is_cloze() {
        return;
    }
    let (front, back) = template_formats(draft);
    let name = format!("Card {}", draft.templates.len().saturating_add(1));
    draft.templates.push(Template {
        name: TextEdit::new(name),
        front: TextEdit::new(front),
        back: TextEdit::new(back),
        ord: None,
    });
}

/// The front and back a new card starts with: the first field on the front and
/// the last one on the back, so the card renders on notes that have text.
fn template_formats(draft: &Draft) -> (String, String) {
    let field = |index: usize| {
        draft
            .fields
            .get(index)
            .map(|field| field.text.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| String::from("Front"))
    };
    let front = field(0);
    let back = field(draft.fields.len().saturating_sub(1));
    (
        format!("{{{{{front}}}}}"),
        format!("{{{{FrontSide}}}}\n\n<hr id=answer>\n\n{{{{{back}}}}}"),
    )
}

/// Removes one card template, keeping the last one a note type needs.
pub fn remove_card(state: &mut AppState, index: usize) {
    let Some(draft) = state.note_types.draft.as_mut() else {
        return;
    };
    if draft.templates.len() > 1 && index < draft.templates.len() {
        let _ = draft.templates.remove(index);
    }
}

/// Opens the new-note-type dialog on an empty name, with the name ready to
/// type.
pub fn open_create(state: &mut AppState, tx: &mut Tx) {
    state.note_types.create = Some(Create::default());
    tx.focus("note-types-create-name", true);
}

/// Closes the new-note-type dialog and drops what was typed into it.
pub fn close_create(state: &mut AppState) {
    state.note_types.create = None;
}

/// Stores the note type the dialog describes and selects it.
pub fn submit_create(state: &mut AppState) {
    let Some(create) = state.note_types.create.as_ref() else {
        return;
    };
    let name = create.name.text.trim().to_owned();
    if name.is_empty() {
        if let Some(create) = state.note_types.create.as_mut() {
            create.error = Some(String::from("A note type needs a name"));
        }
        return;
    }
    let mut model = create.shape.definition();
    model.name = name;
    // The stock kind is what a type reads as, and a new type is the user's.
    model.original_stock_kind = None;
    match state.store.create_model(&model) {
        Ok(stored) => {
            state.note_types.create = None;
            state.note_types.selected = Some(stored.id);
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Note type created");
        }
        Err(error) => {
            if let Some(create) = state.note_types.create.as_mut() {
                create.error =
                    Some(format!("Could not create note type: {error}"));
            }
        }
    }
}

/// Deletes a note type with every note and card of it.
pub fn remove_note_type(state: &mut AppState, id: Id, _tx: &mut Tx) {
    match state.store.remove_model(id) {
        Ok(()) => {
            state.confirmation = None;
            state.note_types.selected = None;
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Note type removed");
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove note type: {error}"),
            );
        }
    }
}
