//! Deck actions: create, rename, remove, archive, export, import, and routing.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    thread,
};

use ranki_model::Id;
use rune::{FileDialogOptions, TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, UiAction};

use super::{
    refresh,
    state::{ArchiveJob, ArchiveResult},
    tree::due_total,
};

pub(super) fn open_create(state: &mut AppState) {
    state.decks_ui.create_open = true;
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
}

pub(super) fn start_rename(state: &mut AppState, id: Id) {
    if let Some(deck) = state.decks.iter().find(|deck| deck.id == id) {
        state.decks_ui.rename = Some(id);
        state.decks_ui.rename_edit = TextEdit::new(deck.name.clone());
    }
}

pub(super) fn submit_create(state: &mut AppState, _tx: &mut Tx) {
    let name = state.decks_ui.create_edit.text.trim().to_owned();
    if name.is_empty() {
        state.decks_ui.create_error =
            Some(String::from("Deck name cannot be empty"));
        return;
    }
    match state.store.create_deck(&name) {
        Ok(deck) => {
            for (index, _) in deck.name.match_indices("::") {
                if let Some(prefix) = deck.name.get(..index) {
                    let _ = state.expanded.insert(prefix.to_owned());
                }
            }
            state.decks_ui.create_edit = TextEdit::new("");
            state.decks_ui.create_error = None;
            state.decks_ui.create_open = false;
            state.reload_collection();
            refresh(state);
            state.selected = Some(deck.id);
            state.add.deck_id = Some(deck.id);
            state.toast(ToastKind::Success, "Deck created");
            state.persist_ui();
        }
        Err(error) => {
            state.clear_toast_if(None);
            state.decks_ui.create_error =
                Some(format!("Could not create deck: {error}"));
        }
    }
}

pub(super) fn submit_rename(state: &mut AppState, id: Id, _tx: &mut Tx) {
    let name = state.decks_ui.rename_edit.text.trim().to_owned();
    if name.is_empty() {
        state.toast(ToastKind::Error, "Deck name cannot be empty");
        return;
    }
    let old = state
        .decks
        .iter()
        .find(|deck| deck.id == id)
        .map(|deck| deck.name.clone());
    match state.store.rename_deck(id, &name) {
        Ok(_) => {
            state.decks_ui.rename = None;
            if let Some(old) = old {
                rename_expanded_paths(state, &old, &name);
            }
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Deck renamed");
            state.persist_ui();
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not rename deck: {error}"),
            );
        }
    }
}

fn rename_expanded_paths(state: &mut AppState, old: &str, new: &str) {
    if old == new {
        return;
    }
    let prefix = format!("{old}::");
    let mut renamed = HashSet::with_capacity(state.expanded.len());
    for path in state.expanded.drain() {
        if path == old {
            let _ = renamed.insert(new.to_owned());
        } else if let Some(rest) = path.strip_prefix(&prefix) {
            let _ = renamed.insert(format!("{new}::{rest}"));
        } else {
            let _ = renamed.insert(path);
        }
    }
    state.expanded = renamed;
}

/// Removes a deck after its confirmation and refreshes the screen.
pub fn remove_deck(state: &mut AppState, id: Id, _tx: &mut Tx) {
    match state.store.remove_deck(id) {
        Ok(()) => {
            state.confirmation = None;
            state.toast(ToastKind::Success, "Deck removed");
            state.reload_collection();
            refresh(state);
            if state.selected == Some(id) {
                state.selected = None;
            }
            state.persist_ui();
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove deck: {error}"),
            );
        }
    }
}

fn run_archive(job: ArchiveJob) -> ArchiveResult {
    match job {
        ArchiveJob::Import {
            path,
            collection,
            media_dir,
            name,
        } => {
            let result = ranki_format::import_apkg_with_options(
                &path,
                &collection,
                &media_dir,
                ranki_format::ImportOptions::default(),
            )
            .map(|report| {
                format!(
                    "Imported {} notes, {} cards, {} media from {name}",
                    report.notes, report.cards, report.media
                )
            })
            .map_err(|error| error.to_string());
            ArchiveResult::Import { name, result }
        }
        ArchiveJob::Export {
            path,
            collection,
            media_dir,
            name,
            id,
        } => {
            let result = ranki_format::export_deck_apkg(
                &collection,
                &media_dir,
                &path,
                id,
            )
            .map(|()| format!("Exported {name} to {}", path.display()))
            .map_err(|error| format!("Could not export {name}: {error}"));
            ArchiveResult::Export { result }
        }
    }
}

fn spawn_archive(state: &mut AppState, job: ArchiveJob) {
    let is_import = matches!(&job, ArchiveJob::Import { .. });
    let slot = Arc::clone(&state.decks_ui.job_result);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-apkg"))
        .spawn(move || {
            let result = run_archive(job);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        });
    if let Err(error) = spawned {
        if is_import {
            state.import_running = false;
        }
        state.toast(
            ToastKind::Error,
            format!("Could not start package job: {error}"),
        );
    }
}

pub(super) fn export_deck(state: &mut AppState, id: Id, tx: &mut Tx) {
    let Some(deck) = state.decks.iter().find(|deck| deck.id == id).cloned()
    else {
        return;
    };
    let name = deck.name.clone();
    state.toast(ToastKind::Success, format!("Exporting {name}..."));
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let directory = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let options = FileDialogOptions {
        title: String::from("Export deck"),
        directory: Some(directory),
        file_name: Some(export_file_name(&name)),
        ..FileDialogOptions::default()
    };
    tx.save_file(options, move |state: &mut AppState, result, _tx| {
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose export path: {error}"),
                );
                return;
            }
        };
        spawn_archive(
            state,
            ArchiveJob::Export {
                path,
                collection,
                media_dir,
                name,
                id,
            },
        );
    });
}

fn export_file_name(deck_name: &str) -> String {
    let safe = deck_name
        .trim()
        .replace("::", " - ")
        .chars()
        .map(|character| {
            if character.is_alphanumeric()
                || matches!(character, ' ' | '-' | '_' | '.')
            {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let stem = safe
        .trim_matches(|character| matches!(character, '.' | ' ' | '-' | '_'));
    if stem.is_empty() {
        String::from("deck.apkg")
    } else {
        format!("{stem}.apkg")
    }
}

pub(super) fn import_deck(state: &mut AppState, tx: &mut Tx) {
    if state.import_running {
        state.toast(
            ToastKind::Error,
            "An import is already running. Wait for it to finish.",
        );
        return;
    }
    let seq = state.set_toast(ToastKind::Success, "Importing package...");
    let options = FileDialogOptions {
        title: String::from("Import deck"),
        ..FileDialogOptions::default()
    }
    .filter("Anki package", &["apkg", "colpkg"]);
    tx.pick_file(options, move |state: &mut AppState, result, _tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            Ok(None) => {
                if state.toast_seq == seq {
                    state.clear_toast_if(None);
                }
                return;
            }
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose package: {error}"),
                );
                return;
            }
        };
        let Some(path) = handle.path().map(Path::to_path_buf) else {
            state.toast(
                ToastKind::Error,
                "Could not choose package: no local path",
            );
            return;
        };
        if !is_anki_package(&path) {
            state.toast(
                ToastKind::Error,
                format!("Not an Anki package: {}", path.display()),
            );
            return;
        }
        if state.import_running {
            state.toast(
                ToastKind::Error,
                "An import is already running. Wait for it to finish.",
            );
            return;
        }
        let name = path.display().to_string();
        let collection = state.options.paths.collection.clone();
        let media_dir = state.options.paths.media_dir.clone();
        state.import_running = true;
        state.toast(ToastKind::Success, format!("Importing {name}..."));
        spawn_archive(
            state,
            ArchiveJob::Import {
                path,
                collection,
                media_dir,
                name,
            },
        );
    });
}

fn is_anki_package(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("apkg")
                || extension.eq_ignore_ascii_case("colpkg")
        })
}

pub(super) fn toggle_deck(state: &mut AppState, path: String) {
    if !state.expanded.remove(&path) {
        let _ = state.expanded.insert(path);
    }
    state.decks_ui.menu = None;
    state.decks_ui.invalidate();
    state.persist_ui();
}

pub(super) fn study(state: &mut AppState, id: Option<Id>, tx: &mut Tx) {
    state.decks_ui.menu = None;
    crate::review::start(state, id, tx);
}

/// Routes a deck action.
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::CreateDeck => {
            open_create(state);
        }
        UiAction::FocusDeckSearch => {
            tx.focus("decks-search", true);
        }
        UiAction::NextDeck => {
            let current = state.selected;
            let next =
                state.decks.iter().enumerate().find_map(|(index, deck)| {
                    if Some(deck.id) != current
                        && due_total(
                            state
                                .decks_ui
                                .stats
                                .get(index)
                                .copied()
                                .unwrap_or_default(),
                        ) > 0
                    {
                        Some(deck.id)
                    } else {
                        None
                    }
                });
            if let Some(id) = next {
                state.selected = Some(id);
                state.persist_ui();
            }
        }
        UiAction::Reload => {
            state.reload_collection();
            refresh(state);
        }
        _ => {}
    }
}
