//! Deck packages: the `.apkg` import and export jobs run off the UI thread.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    thread,
};

use ranki_model::Id;
use rune::{FileDialogOptions, Tx};

use crate::app::{State as AppState, ToastKind};

use super::csv_import::{self, write_notes};
use super::state::{ArchiveJob, ArchiveResult};

fn run_archive(job: ArchiveJob) -> ArchiveResult {
    match job {
        ArchiveJob::Import {
            path,
            collection,
            media_dir,
            name,
            state,
        } => {
            let result = ranki_format::import_apkg_with_options(
                &path,
                &collection,
                &media_dir,
                ranki_format::ImportOptions::default(),
            )
            .map(|report| {
                if let Some(read) = state
                    && let Err(error) = ranki_format::shared::record_link(
                        &collection,
                        &path,
                        read,
                    )
                {
                    eprintln!("ranki: shared: {error}");
                }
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
        ArchiveJob::ImportCsv {
            collection,
            notes,
            name,
        } => {
            let result = write_notes(&collection, &notes);
            ArchiveResult::ImportCsv { name, result }
        }
    }
}

pub(super) fn spawn_archive(state: &mut AppState, job: ArchiveJob) {
    let is_import = matches!(
        &job,
        ArchiveJob::Import { .. } | ArchiveJob::ImportCsv { .. }
    );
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
    if state.import_running {
        // Both jobs report through one slot, so a finished export would
        // replace the import result the screen still has to adopt.
        state.toast(
            ToastKind::Error,
            "An import is running. Wait for it to finish.",
        );
        return;
    }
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
    .filter("Deck or spreadsheet", &["apkg", "colpkg", "csv"]);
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
        if is_csv(&path) {
            if state.toast_seq == seq {
                state.clear_toast_if(Some(seq));
            }
            csv_import::open(state, &path);
            return;
        }
        if !is_anki_package(&path) {
            state.toast(
                ToastKind::Error,
                format!("Not an Anki package or CSV file: {}", path.display()),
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
                state: ranki_format::shared::package_state(&path),
                path,
                collection,
                media_dir,
                name,
            },
        );
    });
}

fn is_csv(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
}

fn is_anki_package(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("apkg")
                || extension.eq_ignore_ascii_case("colpkg")
        })
}
