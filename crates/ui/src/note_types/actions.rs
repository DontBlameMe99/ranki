//! Note type actions: the draft's edits, the store writes, and the dialogs.

use ranki_model::{Id, StockModelKind, Store, StoreError};
use rune::{Mods, PointerPress, TextEdit, Tx};

use crate::app::{Confirmation, State as AppState, ToastKind, View};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::state::{Create, Draft, Menu, Template};

/// Loads the screen: keeps the selection on a stored type and reloads its
/// draft, so entering the screen drops an unsaved edit.
pub fn refresh(state: &mut AppState) {
    state
        .note_types
        .selection
        .retain(|id| state.models.iter().any(|model| model.id == *id));
    if state.note_types.selection.primary().is_none()
        && let Some(first) = state.models.first()
    {
        state.note_types.selection.select(first.id);
    }
    state.note_types.draft = state
        .note_types
        .selection
        .primary()
        .and_then(|id| draft_for(state, *id));
    state.note_types.error = None;
    // A type's note count labels its row; a store that cannot answer leaves
    // the last counts, and no banner over a decorative number.
    if let Ok(counts) = state.store.model_note_counts() {
        state.note_types.notes = counts;
    }
    state.note_types.revision = state.note_types.revision.wrapping_add(1);
}

/// Adopts a landed write without reloading the draft: edits typed while
/// the write was in flight stay in the form. A draft whose type is gone,
/// or no longer the selected one, reloads from the selection instead.
pub fn refresh_after_write(state: &mut AppState) {
    state
        .note_types
        .selection
        .retain(|id| state.models.iter().any(|model| model.id == *id));
    if state.note_types.selection.primary().is_none()
        && let Some(first) = state.models.first()
    {
        state.note_types.selection.select(first.id);
    }
    let primary = state.note_types.selection.primary().copied();
    let draft_id = state.note_types.draft.as_ref().map(Draft::id);
    let stored = draft_id.is_some_and(|id| {
        primary == Some(id) && state.models.iter().any(|model| model.id == id)
    });
    if !stored {
        state.note_types.draft = primary.and_then(|id| draft_for(state, id));
        state.note_types.error = None;
    }
    if let Ok(counts) = state.store.model_note_counts() {
        state.note_types.notes = counts;
    }
    state.note_types.revision = state.note_types.revision.wrapping_add(1);
}

fn draft_for(state: &AppState, id: Id) -> Option<Draft> {
    state
        .models
        .iter()
        .find(|model| model.id == id)
        .map(Draft::load)
}

/// Applies a click on one type: a plain click edits it, and a Ctrl or Shift
/// click grows the selection the row menu acts on.
pub fn click(state: &mut AppState, id: Id, mods: Mods) {
    let order = state
        .models
        .iter()
        .map(|model| model.id)
        .collect::<Vec<_>>();
    state.note_types.selection.click(id, &order, mods);
    // The screen always edits one type, so a toggle that drops the last pick
    // keeps it.
    if state.note_types.selection.is_empty() {
        state.note_types.selection.select(id);
    }
    follow(state);
}

/// Opens the row menu on `id`, picking it first when the selection did not
/// already hold it. A press inside the selection keeps every pick, so the menu
/// speaks for all of them.
pub fn open_menu(state: &mut AppState, id: Id, at: PointerPress) {
    if !state.note_types.selection.contains(&id) {
        click(state, id, Mods::default());
    }
    state.note_types.menu = Some(Menu { id, at });
}

/// Loads the anchor's draft, keeping the one already open for it.
fn follow(state: &mut AppState) {
    let anchor = state.note_types.selection.primary().copied();
    if anchor.is_some()
        && anchor == state.note_types.draft.as_ref().map(Draft::id)
    {
        return;
    }
    state.note_types.draft = anchor.and_then(|id| draft_for(state, id));
    state.note_types.error = None;
}

/// Asks first, then deletes `ids` with every note and card of them.
pub fn ask_remove(state: &mut AppState, ids: Vec<Id>) {
    if ids.is_empty() {
        return;
    }
    let names = ids
        .iter()
        .map(|id| {
            state
                .models
                .iter()
                .find(|model| model.id == *id)
                .map_or_else(
                    || format!("Note type {id}"),
                    |model| model.name.clone(),
                )
        })
        .collect();
    state.confirmation = Some(Confirmation::RemoveNoteType { ids, names });
}

/// Asks first, then deletes the note types no card uses. Anki's core types
/// stay even when unused, and a collection always keeps one type to add cards
/// with.
pub fn ask_remove_unused(state: &mut AppState) {
    let used = match state.store.models_with_cards() {
        Ok(used) => used,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read note types: {error}"),
            );
            return;
        }
    };
    // Only the stock types themselves stay. A clone or a genanki type
    // reads as a stock kind, but it is not one, so an unused one goes.
    let mut unused: Vec<Id> = state
        .models
        .iter()
        .filter(|model| StockModelKind::from_exact_name(&model.name).is_none())
        .map(|model| model.id)
        .filter(|id| !used.contains(id))
        .collect();
    if unused.len() == state.models.len()
        && let Some(keep) = state.models.first()
    {
        unused.retain(|id| *id != keep.id);
    }
    if unused.is_empty() {
        state.toast(ToastKind::Warning, String::from("No unused note types"));
        return;
    }
    state.confirmation =
        Some(Confirmation::RemoveUnusedNoteTypes { ids: unused });
}

/// Deletes the unused note types a confirmation accepted, keeping any that
/// gained cards while the dialog was open and every core type.
pub fn remove_unused(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    let used = match state.store.models_with_cards() {
        Ok(used) => used,
        Err(error) => {
            state.confirmation = None;
            state.toast(
                ToastKind::Error,
                format!("Could not read note types: {error}"),
            );
            return;
        }
    };
    // The dialog skips core types. Checking again here, where the deletion
    // happens, keeps them safe from any other caller.
    let unused: Vec<Id> = ids
        .iter()
        .copied()
        .filter(|id| !used.contains(id))
        .filter(|id| {
            !state.models.iter().any(|model| {
                model.id == *id
                    && StockModelKind::from_exact_name(&model.name).is_some()
            })
        })
        .collect();
    if unused.is_empty() {
        state.confirmation = None;
        state.toast(ToastKind::Warning, String::from("No unused note types"));
        return;
    }
    state.confirmation = None;
    state.note_types.selection.clear();
    state.models.retain(|model| !unused.contains(&model.id));
    queue_write(state, move |store| {
        // Rechecked here, behind every write queued before this one: a
        // type that gained cards while its removal was owed is not unused
        // any more, and core types stay safe from any caller.
        let targets = unused_targets(store, unused);
        if targets.is_empty() {
            return Outcome {
                after: AfterWrite::NoteTypes,
                toast: Some((
                    ToastKind::Warning,
                    String::from("No unused note types"),
                )),
                ..Outcome::default()
            };
        }
        match remove_models(store, &targets) {
            Ok(count) => Outcome {
                after: AfterWrite::NoteTypes,
                toast: Some((ToastKind::Success, removed(count))),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("remove note type"),
                after: AfterWrite::NoteTypes,
                ..Outcome::default()
            },
        }
    });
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
    // The save assigns ordinals to new templates. Keeping them in the
    // live draft preserves those identities while edits made in flight
    // stay, so a later save cannot reshuffle them.
    if let Some(draft) = state.note_types.draft.as_mut() {
        for (template, ord) in draft
            .templates
            .iter_mut()
            .zip(model.template_ordinals.iter().copied())
        {
            template.ord = Some(ord);
        }
    }
    if let Some(stored) =
        state.models.iter_mut().find(|stored| stored.id == model.id)
    {
        stored.clone_from(&model);
    }
    queue_write(state, move |store| match store.update_model(&model) {
        Ok(()) => Outcome {
            after: AfterWrite::NoteTypes,
            toast: Some((ToastKind::Success, String::from("Note type saved"))),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("save note type"),
            after: AfterWrite::NoteTypes,
            ..Outcome::default()
        },
    });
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
    let model_from = state.note_types.draft.as_ref().map(Draft::model);
    state.note_types.create = None;
    queue_write(state, move |store| match store.create_model(&model) {
        Ok(stored) => Outcome {
            select_model: Some(stored.id),
            model_from,
            after: AfterWrite::NoteTypes,
            toast: Some((
                ToastKind::Success,
                String::from("Note type created"),
            )),
            ..Outcome::default()
        },
        // A name the store refuses reads as its own message.
        Err(StoreError::InvalidData(message)) => Outcome {
            after: AfterWrite::NoteTypes,
            toast: Some((ToastKind::Error, message)),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("create note type"),
            after: AfterWrite::NoteTypes,
            ..Outcome::default()
        },
    });
}

/// Deletes the note types with every note and card of them.
pub fn remove_note_types(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    let owned = ids.to_vec();
    state.confirmation = None;
    state.note_types.selection.clear();
    state.models.retain(|model| !owned.contains(&model.id));
    queue_write(state, move |store| match remove_models(store, &owned) {
        Ok(count) => Outcome {
            after: AfterWrite::NoteTypes,
            toast: Some((ToastKind::Success, removed(count))),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("remove note type"),
            after: AfterWrite::NoteTypes,
            ..Outcome::default()
        },
    });
}

/// The ids still unused and unprotected on `store` right now.
fn unused_targets(store: &dyn Store, ids: Vec<Id>) -> Vec<Id> {
    let used = store.models_with_cards().unwrap_or_default();
    let models = store.models().unwrap_or_default();
    ids.into_iter()
        .filter(|id| {
            !used.contains(id)
                && models.iter().find(|model| model.id == *id).is_none_or(
                    |model| {
                        StockModelKind::from_exact_name(&model.name).is_none()
                    },
                )
        })
        .collect()
}
/// Deletes each type in turn, stopping at the first refusal.
fn remove_models(
    store: &mut dyn Store,
    ids: &[Id],
) -> Result<usize, StoreError> {
    let mut count = 0_usize;
    for id in ids {
        store.remove_model(*id)?;
        count = count.saturating_add(1);
    }
    Ok(count)
}

/// What a removal says, whichever count of types it took.
fn removed(types: usize) -> String {
    if types == 1 {
        String::from("Note type removed")
    } else {
        format!("{types} note types removed")
    }
}
