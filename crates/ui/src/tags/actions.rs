//! Tag actions: the collection's tag list, the store writes, and the dialog.

use ranki_model::StoreError;
use rune::{PointerPress, TextEdit, Tx};

use crate::app::{Confirmation, State as AppState, ToastKind, View};

use super::state::{Dialog, DialogKind, is_child_of};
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
    // A tag that left the collection leaves the selection with it.
    state
        .tags
        .selection
        .retain(|name| state.tags.tags.iter().any(|tag| &tag.name == name));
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

/// Applies a click on one tag: a plain click selects it alone, and a Ctrl or
/// Shift click grows the selection the row menu acts on.
pub fn click_tag(state: &mut AppState, tag: &str, tx: &Tx) {
    let mods = tx.mods();
    // A toggle takes no range, so it needs none of the list.
    let order = if mods.shift {
        state.tags.visible_names()
    } else {
        Vec::new()
    };
    state.tags.selection.click(tag.to_owned(), &order, mods);
}

/// Opens the menu a right click asked for, picking the tag first when the
/// selection did not already hold it.
pub fn open_menu(state: &mut AppState, tag: &str, at: PointerPress) {
    if !state.tags.selection.contains(&tag.to_owned()) {
        state.tags.selection.select(tag.to_owned());
    }
    state.tags.menu = Some(at);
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
        // A name the store refuses reads as the dialog's own message.
        Err(StoreError::InvalidData(message)) => fail(state, message),
        Err(error) => fail(state, format!("Could not save tag: {error}")),
    }
}

/// Asks first, then removes `names` from every note that carries them.
///
/// The counts the dialog reads are sums, so only a single name takes its own
/// note and child counts.
pub fn ask_remove(state: &mut AppState, names: Vec<String>) {
    if names.is_empty() {
        return;
    }
    let (notes, children) = state
        .tags
        .tags
        .iter()
        .filter(|tag| names.contains(&tag.name))
        .fold((0_usize, 0_usize), |(notes, children), tag| {
            let under = state
                .tags
                .tags
                .iter()
                .filter(|other| is_child_of(&other.name, &tag.name))
                .count();
            (
                notes.saturating_add(tag.notes),
                children.saturating_add(under),
            )
        });
    state.confirmation = Some(Confirmation::RemoveTag {
        names,
        notes,
        children,
    });
}

/// Removes the tags from every note that carries them, once the screen asked
/// first. A tag takes the tags under it with it.
pub fn remove_tags(state: &mut AppState, names: &[String], _tx: &mut Tx) {
    state.confirmation = None;
    let written = state.store.remove_tags(names);
    state.reload_collection();
    refresh(state);
    match written {
        Ok(notes) => {
            state.toast(ToastKind::Success, removing(names.len(), notes));
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove tag: {error}"),
            );
        }
    }
}

/// Asks first, then deletes every tag that no note carries.
pub fn ask_remove_unused(state: &mut AppState) {
    let tags = match state.store.unused_tags() {
        Ok(tags) => tags.len(),
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read tags: {error}"),
            );
            return;
        }
    };
    if tags == 0 {
        state.toast(ToastKind::Warning, String::from("No unused tags"));
        return;
    }
    state.confirmation = Some(Confirmation::RemoveUnusedTags { tags });
}

/// Deletes every tag that no note carries, once the screen asked first.
pub fn remove_unused(state: &mut AppState) {
    match state.store.remove_unused_tags() {
        Ok(tags) => {
            state.confirmation = None;
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, removing_unused(tags));
        }
        Err(error) => {
            state.confirmation = None;
            state.toast(
                ToastKind::Error,
                format!("Could not remove tags: {error}"),
            );
        }
    }
}

/// What a delete of unused tags says, whichever count it took.
fn removing_unused(tags: usize) -> String {
    match tags {
        1 => String::from("1 unused tag deleted"),
        tags => format!("{tags} unused tags deleted"),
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

/// What one removal says, whichever count of tags it took.
fn removing(tags: usize, notes: usize) -> String {
    if tags == 1 {
        return removed(notes);
    }
    format!("{tags} tags removed")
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
