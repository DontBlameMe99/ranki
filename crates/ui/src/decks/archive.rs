//! Deck packages: the `.apkg` import and export jobs run off the UI thread.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    thread,
};

use ranki_format::backup::data_dir;
use ranki_model::Id;
use rune::{Cursor, El, FileDialogOptions, Tx, col, row, text};
use rune_kit as kit;

use crate::app::{State as AppState, ToastKind};
use crate::components::{self, Tip, Tone};
use crate::icons;
use crate::save;
use crate::theme::{Pad, Space, Style, TEXT_CAPTION, TEXT_LABEL};

use super::csv_import::{self, write_notes};
use super::state::{ArchiveJob, ArchiveResult, Export, Import};
use super::style::state_colors;

fn run_archive(job: ArchiveJob) -> ArchiveResult {
    match job {
        ArchiveJob::Import {
            path,
            collection,
            media_dir,
            name,
            state,
            options,
        } => {
            let result = ranki_format::import_apkg_with_options(
                &path,
                &collection,
                &media_dir,
                options,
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
            options,
        } => {
            let exported =
                save::write_package(&file, &collection, |destination| {
                    ranki_format::export_deck_apkg_with_options(
                        &collection,
                        &media_dir,
                        destination,
                        id,
                        options,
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

/// Opens the export dialog for a deck, with Anki's two choices.
pub(super) fn open_export(state: &mut AppState, id: Id) {
    state.decks_ui.export = Some(Export::new(id));
}

/// The export dialog: what the package carries, then where it goes.
pub(super) fn export_dialog(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
) {
    let Some(export) = state.decks_ui.export else {
        return;
    };
    let style = state_colors(state);
    let body = col()
        .w_full()
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::BLOCK)
        .child(choice(
            kit,
            style,
            "deck-export-scheduling",
            "Include scheduling information",
            "Keeps each card's due date and review history. Off starts the cards fresh in Anki.",
            export.with_scheduling,
            |state: &mut AppState| {
                if let Some(export) = state.decks_ui.export.as_mut() {
                    export.with_scheduling = !export.with_scheduling;
                }
            },
        ))
        .child(choice(
            kit,
            style,
            "deck-export-media",
            "Include media",
            "Adds the images and sounds the cards use.",
            export.with_media,
            |state: &mut AppState| {
                if let Some(export) = state.decks_ui.export.as_mut() {
                    export.with_media = !export.with_media;
                }
            },
        ))
        .child(
            row().w_full().justify_end().child(
                components::button(
                    style,
                    Tone::Primary,
                    &icons::ARCHIVE,
                    "Export",
                )
                .key("deck-export-submit")
                .on_press_tx(choose_destination),
            ),
        );
    kit::Dialog::new("deck-export", "Export deck")
        .width(420.0)
        .fit()
        .open(true)
        .on_close(|state: &mut AppState| state.decks_ui.export = None)
        .child(body)
        .build(kit, layer);
}

/// A labelled switch, with its explanation as the row's tooltip.
fn choice<F>(
    kit: &kit::Kit,
    style: Style,
    key: &'static str,
    label: &'static str,
    help: &'static str,
    on: bool,
    toggle: F,
) -> El
where
    F: Fn(&mut AppState) + 'static,
{
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap_by(Space::BLOCK)
        .tip(help)
        .child(col().grow(1.0).min_w(0.0).child(
            text(label).font(TEXT_LABEL).color(style.colors.text).wrap(),
        ))
        .child(
            kit::Switch::new(on)
                .label(label)
                .hide_label()
                .on_toggle(toggle)
                .build(kit)
                .cursor(Cursor::Pointer)
                .key(key),
        )
}

/// Asks where the package goes and starts writing it.
fn choose_destination(state: &mut AppState, tx: &mut Tx) {
    if state.import_running {
        // Both jobs report through one slot, so a finished export would
        // replace the import result the screen still has to adopt.
        state.toast(
            ToastKind::Error,
            "An import is running. Wait for it to finish.",
        );
        return;
    }
    let Some(export) = state.decks_ui.export else {
        return;
    };
    let Some(deck) = state.decks.iter().find(|deck| deck.id == export.deck)
    else {
        state.decks_ui.export = None;
        state.toast(ToastKind::Error, "That deck no longer exists.");
        return;
    };
    let name = deck.name.clone();
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let options = package_options(export);
    let picker = FileDialogOptions {
        title: String::from("Export deck"),
        directory: Some(data_dir(&collection).to_path_buf()),
        file_name: Some(export_file_name(&name)),
        ..FileDialogOptions::default()
    };
    tx.pick_save_file(picker, move |state: &mut AppState, result, _tx| {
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
        // A cancelled picker leaves the dialog open with the choices as they
        // were.
        state.decks_ui.export = None;
        state.toast(ToastKind::Success, format!("Exporting {name}..."));
        spawn_archive(
            state,
            ArchiveJob::Export {
                file,
                collection,
                media_dir,
                name,
                id: export.deck,
                options,
            },
        );
    });
}

/// The package choices the dialog asked for, on Anki's other defaults.
fn package_options(export: Export) -> ranki_format::ExportOptions {
    ranki_format::ExportOptions {
        with_scheduling: export.with_scheduling,
        with_media: export.with_media,
        ..ranki_format::ExportOptions::default()
    }
}

/// Seeds the export dialog for the headless renderer.
pub fn seed_scene(state: &mut AppState) {
    let deck = state
        .decks
        .iter()
        .find(|deck| deck.name != "Default")
        .or_else(|| state.decks.first());
    if let Some(deck) = deck {
        state.decks_ui.export = Some(Export::new(deck.id));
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
        let kind = ranki_format::detect_package_kind(&path).ok();
        if !merges(kind, &path) {
            state.toast(
                ToastKind::Error,
                "A .colpkg replaces the whole collection. Restore it from the command line instead.",
            );
            return;
        }
        state.decks_ui.import = Some(Import::new(path));
    });
}

/// The import dialog: what comes along, then the package starts merging.
pub(super) fn import_dialog(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
) {
    let Some(import) = state.decks_ui.import.as_ref() else {
        return;
    };
    let style = state_colors(state);
    let name = import.path.file_name().map_or_else(
        || import.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let body = col()
        .w_full()
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::BLOCK)
        .child(
            text(name)
                .font(TEXT_CAPTION)
                .color(style.colors.subtext)
                .wrap_anywhere(),
        )
        .child(choice(
            kit,
            style,
            "deck-import-scheduling",
            "Include scheduling information",
            "Keeps each card's due date and review history from the package. Off starts the cards fresh.",
            import.with_scheduling,
            |state: &mut AppState| {
                if let Some(import) = state.decks_ui.import.as_mut() {
                    import.with_scheduling = !import.with_scheduling;
                }
            },
        ))
        .child(choice(
            kit,
            style,
            "deck-import-media",
            "Include media",
            "Copies the images and sounds the cards use.",
            import.with_media,
            |state: &mut AppState| {
                if let Some(import) = state.decks_ui.import.as_mut() {
                    import.with_media = !import.with_media;
                }
            },
        ))
        .child(
            row().w_full().justify_end().child(
                components::button(
                    style,
                    Tone::Primary,
                    &icons::UPLOAD,
                    "Import",
                )
                .key("deck-import-submit")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    start_import(state);
                }),
            ),
        );
    kit::Dialog::new("deck-import", "Import deck")
        .width(420.0)
        .fit()
        .open(true)
        .on_close(|state: &mut AppState| state.decks_ui.import = None)
        .child(body)
        .build(kit, layer);
}

/// Starts the merge with the choices the dialog asked for.
fn start_import(state: &mut AppState) {
    let Some(import) = state.decks_ui.import.take() else {
        return;
    };
    let name = import.path.display().to_string();
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let options = import_options(&import);
    let state_before = ranki_format::shared::package_state(&import.path);
    state.import_running = true;
    state.toast(ToastKind::Success, format!("Importing {name}..."));
    spawn_archive(
        state,
        ArchiveJob::Import {
            state: state_before,
            path: import.path,
            collection,
            media_dir,
            name,
            options,
        },
    );
}

/// The package choices the dialog asked for, on Anki's other defaults.
fn import_options(import: &Import) -> ranki_format::ImportOptions {
    ranki_format::ImportOptions {
        with_scheduling: import.with_scheduling,
        with_media: import.with_media,
        ..ranki_format::ImportOptions::default()
    }
}

/// Seeds the import dialog for the headless renderer.
pub fn seed_import(state: &mut AppState) {
    state.decks_ui.import = Some(Import::new(PathBuf::from("shared.apkg")));
}

/// Whether the package merges instead of replacing the collection.
///
/// An unmarked package cannot be told apart from an Anki colpkg by its
/// contents, so its extension decides, as it does for the command line.
fn merges(kind: Option<ranki_format::PackageKind>, path: &Path) -> bool {
    match kind {
        Some(ranki_format::PackageKind::Apkg) => true,
        Some(ranki_format::PackageKind::Colpkg) => false,
        Some(ranki_format::PackageKind::Unknown) | None => !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("colpkg")),
    }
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
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use ranki_model::{DataPaths, NewNote, Store};

    use rune::FileHandle;

    use super::{
        ArchiveJob, ArchiveResult, Export, Import, export_file_name,
        import_options, merges, package_options, run_archive,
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

    fn export_job(state: &State, file: FileHandle, name: &str) -> ArchiveJob {
        ArchiveJob::Export {
            file,
            collection: state.options.paths.collection.clone(),
            media_dir: state.options.paths.media_dir.clone(),
            name: name.to_owned(),
            id: ranki_model::DEFAULT_DECK_ID,
            options: ranki_format::ExportOptions::default(),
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
    fn the_dialog_choices_become_the_package_options() {
        let dialog = Export::new(ranki_model::DEFAULT_DECK_ID);
        assert!(!dialog.with_scheduling, "scheduling starts off");
        assert!(dialog.with_media, "media starts on");

        let options = package_options(dialog);
        assert!(!options.with_scheduling, "the package drops the schedule");
        assert!(options.with_media, "the package carries its media");
    }

    #[test]
    fn the_import_choices_become_the_package_options() {
        let dialog = Import::new(PathBuf::from("shared.apkg"));
        assert!(!dialog.with_scheduling, "scheduling starts off");
        assert!(dialog.with_media, "media starts on");

        let options = import_options(&dialog);
        assert!(!options.with_scheduling, "the merge drops the schedule");
        assert!(options.with_media, "the merge copies its media");
    }

    #[test]
    fn an_unmarked_colpkg_is_refused_like_a_marked_one() {
        use ranki_format::PackageKind;

        let colpkg = Path::new("backup.colpkg");
        assert!(!merges(Some(PackageKind::Colpkg), colpkg));
        assert!(!merges(Some(PackageKind::Unknown), colpkg));
        assert!(!merges(None, colpkg));

        let apkg = Path::new("shared.apkg");
        assert!(merges(Some(PackageKind::Apkg), apkg));
        assert!(merges(Some(PackageKind::Unknown), apkg));
    }

    #[test]
    fn a_deck_name_becomes_a_file_name() {
        assert_eq!(export_file_name("Spanish"), "Spanish.apkg");
        assert_eq!(export_file_name("Spanish::Verbs"), "Spanish - Verbs.apkg");
        assert_eq!(export_file_name("a/b:c"), "a_b_c.apkg");
        assert_eq!(export_file_name(" . "), "deck.apkg");
    }
}
