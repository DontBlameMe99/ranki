//! Deck packages: the `.apkg` import and export jobs run off the UI thread.

use std::{
    path::Path,
    sync::{Arc, PoisonError},
    thread,
};

use ranki_format::backup::data_dir;
use ranki_model::Id;
use rune::{FileDialogOptions, Tx};

use crate::app::{State as AppState, ToastKind};
use crate::save;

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
            file,
            collection,
            media_dir,
            name,
            id,
        } => {
            let exported =
                save::write_package(&file, &collection, |destination| {
                    ranki_format::export_deck_apkg(
                        &collection,
                        &media_dir,
                        destination,
                        id,
                    )
                    .map_err(|error| error.to_string())
                });
            let result = exported
                .map(|()| {
                    format!("Exported {name} to {}", save::describe(&file))
                })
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
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let options = FileDialogOptions {
        title: String::from("Export deck"),
        directory: Some(data_dir(&collection).to_path_buf()),
        file_name: Some(export_file_name(&name)),
        ..FileDialogOptions::default()
    };
    tx.pick_save_file(options, move |state: &mut AppState, result, _tx| {
        let file = match result {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose export path: {error}"),
                );
                return;
            }
        };
        state.toast(ToastKind::Success, format!("Exporting {name}..."));
        spawn_archive(
            state,
            ArchiveJob::Export {
                file,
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
    let options = FileDialogOptions {
        title: String::from("Import deck"),
        ..FileDialogOptions::default()
    }
    .filter("Deck or spreadsheet", &["apkg", "colpkg", "csv"]);
    tx.pick_file(options, move |state: &mut AppState, result, _tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            Ok(None) => return,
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

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use ranki_model::{DataPaths, NewNote, Store};

    use rune::FileHandle;

    use super::{ArchiveJob, ArchiveResult, export_file_name, run_archive};
    use crate::app::{Launch, State};

    fn launched() -> (tempfile::TempDir, State) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.anki2");
        let mut store = ranki_storage::Collection::create(&path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let options = crate::Options {
            paths: DataPaths::new(dir.path()),
            ..crate::Options::default()
        };
        let state = State::launch(Launch {
            store: Box::new(store),
            options,
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        (dir, state)
    }

    fn export_job(state: &State, file: FileHandle, name: &str) -> ArchiveJob {
        ArchiveJob::Export {
            file,
            collection: state.options.paths.collection.clone(),
            media_dir: state.options.paths.media_dir.clone(),
            name: name.to_owned(),
            id: ranki_model::DEFAULT_DECK_ID,
        }
    }

    fn exported(job: ArchiveJob) -> Result<String, String> {
        match run_archive(job) {
            ArchiveResult::Export { result } => result,
            _ => unreachable!("an export job reports an export"),
        }
    }

    fn export(
        state: &State,
        destination: &Path,
        name: &str,
    ) -> Result<String, String> {
        let file = FileHandle::from_path(destination);
        exported(export_job(state, file, name))
    }

    #[test]
    fn a_phone_export_fills_the_document_it_picked() {
        let (_dir, state) = launched();
        let file = FileHandle::from_bytes("Spanish - Verbs.apkg", Vec::new());

        let message =
            exported(export_job(&state, file.clone(), "Spanish::Verbs"))
                .unwrap();

        assert_eq!(message, "Exported Spanish::Verbs to Spanish - Verbs.apkg");
        let bytes = file.read_bytes().unwrap();
        assert_eq!(bytes.get(..2), Some(&b"PK"[..]), "not a zip archive");
    }

    #[test]
    fn a_desktop_export_names_the_path_it_wrote() {
        let (dir, state) = launched();
        let destination = dir.path().join("Spanish.apkg");
        let label = destination.display().to_string();

        let message = export(&state, &destination, "Spanish").unwrap();

        assert_eq!(message, format!("Exported Spanish to {label}"));
        assert!(destination.is_file());
    }

    #[test]
    fn a_deck_name_becomes_a_file_name() {
        assert_eq!(export_file_name("Spanish"), "Spanish.apkg");
        assert_eq!(export_file_name("Spanish::Verbs"), "Spanish - Verbs.apkg");
        assert_eq!(export_file_name("a/b:c"), "a_b_c.apkg");
        assert_eq!(export_file_name(" . "), "deck.apkg");
    }
}
