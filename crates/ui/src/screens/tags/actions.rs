use ranki_model::StoreError;
use rune::{PointerPress, Tx};

use crate::app::{Confirmation, State as AppState, ToastKind, View};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::state::DialogKind;
pub fn refresh(state: &mut AppState) {
    state.tags_refresh();
}

impl AppState {
    fn tags_refresh(&mut self) {
        let result = self
            .store
            .tag_counts()
            .map_err(|error| format!("Could not read tags: {error}"));
        self.tags.apply_load(result);
    }
}

pub fn browse_tag(state: &mut AppState, tag: &str, tx: &mut Tx) {
    state.set_browse_search(&tag_query(tag));
    state.goto(View::Browse, tx);
}

fn tag_query(tag: &str) -> String {
    format!("tag:{}", tag.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn click_tag(state: &mut AppState, tag: &str, tx: &Tx) {
    let mods = tx.mods();
    state.tags.click_tag(&super::state::TagClick {
        tag,
        shift: mods.shift,
        cmd: mods.cmd || mods.ctrl,
    });
}

pub fn select_all(state: &mut AppState) -> bool {
    state.tags.select_all();
    true
}

pub fn open_menu(state: &mut AppState, tag: &str, at: PointerPress) {
    state.tags.open_menu_for(tag, at);
}

pub fn open_add(state: &mut AppState, tx: &mut Tx) {
    state.tags.open_add_dialog();
    tx.focus("tags-add-name", true);
}

pub fn open_rename(state: &mut AppState, from: &str, tx: &mut Tx) {
    state.tags.open_rename_dialog(from);
    tx.focus("tags-rename-name", true);
}

pub fn close_dialog(state: &mut AppState) {
    state.tags.close_dialog();
}

pub fn submit(state: &mut AppState) {
    let Some((kind, name)) = state.tags.prepare_submit() else {
        return;
    };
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

pub fn ask_remove(state: &mut AppState, names: Vec<String>) {
    if names.is_empty() {
        return;
    }
    let (notes, children) = state.tags.removal_counts(&names);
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
    state.tags.remove_tags(&owned);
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
    state.tags.remove_unused();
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
