//! Tag actions: the collection's tag list, the store writes, and the dialog.

use rune::{TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, View};

use super::state::{Dialog, DialogKind};

/// Loads the screen: reads every tag with the notes that carry it.
pub fn refresh(state: &mut AppState) {
    state.tags.error = None;
    match state.store.tag_counts() {
        Ok(tags) => state.tags.tags = tags,
        Err(error) => {
            state.tags.tags.clear();
            state.tags.error = Some(format!("Could not read tags: {error}"));
        }
    }
    state.tags.changed();
}

/// Opens Browse on every card that carries `tag`.
pub fn browse_tag(state: &mut AppState, tag: &str, tx: &mut Tx) {
    state.browse.search = TextEdit::new(tag_query(tag));
    state.goto(View::Browse, tx);
}

/// The Browse search that finds the cards carrying exactly one tag.
fn tag_query(tag: &str) -> String {
    format!("tag:{}", tag.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Opens the tag dialog on an empty name, with the name ready to type.
pub fn open_add(state: &mut AppState, tx: &mut Tx) {
    state.tags.dialog = Some(Dialog {
        kind: DialogKind::Add,
        name: TextEdit::default(),
        error: None,
    });
    tx.focus("tags-add-name", true);
}

/// Opens the same dialog on a stored tag, so the rename starts from its name.
pub fn open_rename(state: &mut AppState, from: &str, tx: &mut Tx) {
    state.tags.dialog = Some(Dialog {
        kind: DialogKind::Rename {
            from: from.to_owned(),
        },
        name: TextEdit::new(from.to_owned()),
        error: None,
    });
    tx.focus("tags-rename-name", true);
}

/// Closes the dialog and drops what was typed into it.
pub fn close_dialog(state: &mut AppState) {
    state.tags.dialog = None;
}

/// Writes the tag the dialog names: a new one registers, a stored one renames
/// every note that carries it.
pub fn submit(state: &mut AppState) {
    let Some(dialog) = state.tags.dialog.as_ref() else {
        return;
    };
    let kind = dialog.kind.clone();
    let name = dialog.name.text.trim().to_owned();
    if name.is_empty() {
        fail(state, String::from("A tag needs a name"));
        return;
    }
    let written = match &kind {
        DialogKind::Add => state.store.register_tag(&name).map(|_stored| 0),
        DialogKind::Rename { from } => state.store.rename_tag(from, &name),
    };
    match written {
        Ok(notes) => {
            state.tags.dialog = None;
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, saved(&kind, notes));
        }
        Err(error) => fail(state, format!("Could not save tag: {error}")),
    }
}

/// Removes a tag from every note that carries it, once the screen asked first.
pub fn remove_tag(state: &mut AppState, name: &str, _tx: &mut Tx) {
    match state.store.remove_tag(name) {
        Ok(notes) => {
            state.confirmation = None;
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, removed(notes));
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove tag: {error}"),
            );
        }
    }
}

/// What a write says when it succeeded.
fn saved(kind: &DialogKind, notes: usize) -> String {
    match kind {
        DialogKind::Add => String::from("Tag added"),
        DialogKind::Rename { .. } if notes == 0 => String::from("Tag renamed"),
        DialogKind::Rename { .. } => {
            format!("Tag renamed on {}", notes_count(notes))
        }
    }
}

fn removed(notes: usize) -> String {
    if notes == 0 {
        String::from("Tag removed")
    } else {
        format!("Tag removed from {}", notes_count(notes))
    }
}

/// A count with its noun, as a toast reads it.
fn notes_count(notes: usize) -> String {
    if notes == 1 {
        format!("{notes} note")
    } else {
        format!("{notes} notes")
    }
}

/// Keeps the dialog open and shows why the write did not happen.
fn fail(state: &mut AppState, message: String) {
    if let Some(dialog) = state.tags.dialog.as_mut() {
        dialog.error = Some(message);
    }
}
