use ranki_model::{StoreError, TagUsage};
use rune::{PointerPress, TextEdit, Tx};

use crate::app::{Confirmation, State as AppState, ToastKind, View};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::state::{Dialog, DialogKind, is_child_of};
pub fn refresh(state: &mut AppState) {
    state.tags.error = None;
    match state.store.tag_counts() {
        Ok(tags) => state.tags.tags = tags,
        Err(error) => {
            state.tags.tags.clear();
            state.tags.error = Some(format!("Could not read tags: {error}"));
        }
    }
    state
        .tags
        .selection
        .retain(|name| state.tags.tags.iter().any(|tag| &tag.name == name));
    state.tags.changed();
}

pub fn browse_tag(state: &mut AppState, tag: &str, tx: &mut Tx) {
    state.browse.search = TextEdit::new(tag_query(tag));
    state.goto(View::Browse, tx);
}

fn tag_query(tag: &str) -> String {
    format!("tag:{}", tag.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn click_tag(state: &mut AppState, tag: &str, tx: &Tx) {
    let mods = tx.mods();
    if mods.shift {
        let order = state.tags.visible_names();
        state.tags.selection.extend(tag.to_owned(), &order);
    } else if mods.cmd || mods.ctrl {
        state.tags.selection.toggle(tag.to_owned());
    } else {
        state.tags.selection.select(tag.to_owned());
    }
}

pub fn open_menu(state: &mut AppState, tag: &str, at: PointerPress) {
    if !state.tags.selection.contains(&tag.to_owned()) {
        state.tags.selection.select(tag.to_owned());
    }
    state.tags.menu = Some(at);
}

pub fn open_add(state: &mut AppState, tx: &mut Tx) {
    state.tags.dialog = Some(Dialog {
        kind: DialogKind::Add,
        name: TextEdit::default(),
        error: None,
    });
    tx.focus("tags-add-name", true);
}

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

pub fn close_dialog(state: &mut AppState) {
    state.tags.dialog = None;
}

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
    match &kind {
        DialogKind::Add => {
            state.tags.tags.push(TagUsage {
                name: name.clone(),
                notes: 0,
            });
            state.tags.tags.sort_by(|a, b| a.name.cmp(&b.name));
        }
        DialogKind::Rename { from } => {
            rename_in_list(&mut state.tags.tags, from, &name);
        }
    }
    state.tags.changed();
    state.tags.dialog = None;
    queue_write(state, move |store| {
        let written = match &kind {
            DialogKind::Add => store.register_tag(&name).map(|_stored| 0),
            DialogKind::Rename { from } => store.rename_tag(from, &name),
        };
        match written {
            Ok(notes) => Outcome {
                after: AfterWrite::Tags,
                ..Outcome::toast(ToastKind::Success, saved(&kind, notes))
            },
            Err(StoreError::InvalidData(message)) => Outcome {
                after: AfterWrite::Tags,
                ..Outcome::toast(ToastKind::Error, message)
            },
            Err(error) => Outcome {
                after: AfterWrite::Tags,
                ..Outcome::failed(error, "save tag")
            },
        }
    });
}

fn rename_in_list(tags: &mut [TagUsage], from: &str, name: &str) {
    let prefix = format!("{from}::");
    for tag in tags {
        if tag.name == from {
            name.clone_into(&mut tag.name);
        } else if let Some(rest) = tag.name.strip_prefix(&prefix) {
            tag.name = format!("{name}::{rest}");
        }
    }
}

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

pub fn remove_tags(state: &mut AppState, names: &[String], _tx: &mut Tx) {
    state.confirmation = None;
    let owned = names.to_vec();
    let count = owned.len();
    state.tags.tags.retain(|tag| {
        !owned
            .iter()
            .any(|name| tag.name == *name || is_child_of(&tag.name, name))
    });
    state
        .tags
        .selection
        .retain(|name| state.tags.tags.iter().any(|tag| &tag.name == name));
    state.tags.changed();
    queue_write(state, move |store| match store.remove_tags(&owned) {
        Ok(notes) => Outcome {
            after: AfterWrite::Tags,
            ..Outcome::toast(ToastKind::Success, removing(count, notes))
        },
        Err(error) => Outcome {
            after: AfterWrite::Tags,
            ..Outcome::failed(error, "remove tag")
        },
    });
}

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

pub fn remove_unused(state: &mut AppState) {
    state.confirmation = None;
    state.tags.tags.retain(|tag| tag.notes > 0);
    state.tags.changed();
    queue_write(state, move |store| match store.remove_unused_tags() {
        Ok(tags) => Outcome {
            after: AfterWrite::Tags,
            ..Outcome::toast(ToastKind::Success, removing_unused(tags))
        },
        Err(error) => Outcome {
            after: AfterWrite::Tags,
            ..Outcome::failed(error, "remove tags")
        },
    });
}

fn removing_unused(tags: usize) -> String {
    match tags {
        1 => String::from("1 unused tag deleted"),
        tags => format!("{tags} unused tags deleted"),
    }
}

fn saved(kind: &DialogKind, notes: usize) -> String {
    match kind {
        DialogKind::Add => String::from("Tag added"),
        DialogKind::Rename { .. } if notes == 0 => String::from("Tag renamed"),
        DialogKind::Rename { .. } => {
            format!("Tag renamed on {}", notes_count(notes))
        }
    }
}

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

fn notes_count(notes: usize) -> String {
    if notes == 1 {
        format!("{notes} note")
    } else {
        format!("{notes} notes")
    }
}

fn fail(state: &mut AppState, message: String) {
    if let Some(dialog) = state.tags.dialog.as_mut() {
        dialog.error = Some(message);
    }
}
