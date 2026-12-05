//! Deck packages: the `.apkg` import and export jobs run off the UI thread.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    thread,
};

use ranki_format::backup::data_dir;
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
            label,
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
            .map(|()| format!("Exported {name} to {label}"))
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
    if cfg!(target_os = "android") {
        spawn_archive(state, phone_export_job(collection, media_dir, name, id));
        return;
    }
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
                label: path.display().to_string(),
                path,
                collection,
                media_dir,
                name,
                id,
            },
        );
    });
}

/// The export job a phone runs. Android refuses the path-based dialog, so the
/// package goes into the folder that holds the collection, named after the
/// deck.
fn phone_export_job(
    collection: PathBuf,
    media_dir: PathBuf,
    name: String,
    id: Id,
) -> ArchiveJob {
    let file_name = export_file_name(&name);
    ArchiveJob::Export {
        path: data_dir(&collection).join(&file_name),
        label: file_name,
        collection,
        media_dir,
        name,
        id,
    }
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
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use ranki_model::{DataPaths, NewNote, Store};

    use super::{
        ArchiveJob, ArchiveResult, export_file_name, phone_export_job,
        run_archive,
    };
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

    fn export_job(state: &State, path: PathBuf, name: &str) -> ArchiveJob {
        ArchiveJob::Export {
            label: path.display().to_string(),
            path,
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
        exported(export_job(state, destination.to_path_buf(), name))
    }

    #[test]
    fn a_phone_export_lands_beside_the_collection_under_the_deck_name() {
        let (dir, state) = launched();
        let job = phone_export_job(
            state.options.paths.collection.clone(),
            state.options.paths.media_dir.clone(),
            String::from("Spanish::Verbs"),
            ranki_model::DEFAULT_DECK_ID,
        );
        let ArchiveJob::Export {
            path, label, id, ..
        } = &job
        else {
            unreachable!("a phone export is an export job");
        };

        assert_eq!(*path, dir.path().join("Spanish - Verbs.apkg"));
        assert_eq!(*label, "Spanish - Verbs.apkg");
        assert_eq!(*id, ranki_model::DEFAULT_DECK_ID);
        let message = exported(job).unwrap();
        assert_eq!(message, "Exported Spanish::Verbs to Spanish - Verbs.apkg");
        let bytes = fs::read(dir.path().join("Spanish - Verbs.apkg")).unwrap();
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
