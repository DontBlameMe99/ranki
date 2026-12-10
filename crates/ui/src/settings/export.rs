//! Export data: a whole-collection `.colpkg` written off the UI thread.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
};

use ranki_format::backup::data_dir;
use rune::{El, FileDialogOptions, FileHandle, Tx};

use crate::{
    app::{State as AppState, ToastKind},
    components::{Tip, Tone},
    icons, save,
    theme::{Palette, Style, TEXT_CAPTION, muted_ink},
};

use super::widgets::{button, setting_row};

/// The default file name a collection export offers.
const FILE_NAME: &str = "collection.colpkg";

/// What a finished export leaves for the UI thread.
type Report = Result<String, String>;

/// The export job: whether one is running, and what the last one left for the
/// UI thread.
#[derive(Default)]
pub struct Job {
    pub running: bool,
    result: Arc<Mutex<Option<Report>>>,
}

/// The paths one export reads from, and the file it fills.
struct Request {
    collection: PathBuf,
    media_dir: PathBuf,
    file: FileHandle,
}

/// The manual full export row, inside the shared Export data card.
pub(super) fn export_row(
    state: &AppState,
    compact: bool,
    colors: Palette,
) -> El {
    let control = if state.settings.export.running {
        rune::text("Exporting...")
            .key("export-progress")
            .font(TEXT_CAPTION)
            .color(muted_ink(colors))
    } else {
        button(
            "export-collection",
            &icons::DOWNLOAD,
            "Export collection",
            Tone::Neutral,
            Style::new(colors, state.theme()),
            None,
            None,
            |app: &mut AppState, tx: &mut Tx| export_collection(app, tx),
        )
    };
    let row = setting_row(
        compact,
        "Export collection",
        Some("Save every deck, note, and media file as one .colpkg backup."),
        control,
        colors,
    );
    // A phone picks the destination in the system file picker, which has no
    // starting folder to name.
    if cfg!(target_os = "android") {
        return row;
    }
    let directory = data_dir(&state.options.paths.collection)
        .display()
        .to_string();
    row.tip_rows([
        String::from("Saves to the file you choose"),
        format!("Starting in {directory}"),
    ])
}

/// Asks where the backup goes, then writes it on a worker thread.
pub(super) fn export_collection(state: &mut AppState, tx: &mut Tx) {
    if state.settings.export.running {
        state.toast(
            ToastKind::Error,
            "An export is already running. Wait for it to finish.",
        );
        return;
    }
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let options = FileDialogOptions {
        title: String::from("Export collection"),
        directory: Some(data_dir(&collection).to_path_buf()),
        file_name: Some(String::from(FILE_NAME)),
        ..FileDialogOptions::default()
    }
    .filter("Anki collection package", &["colpkg"]);
    tx.pick_save_file(options, move |app: &mut AppState, result, _tx| {
        let file = match result {
            Ok(Some(file)) => named(file),
            Ok(None) => return,
            Err(error) => {
                app.toast(
                    ToastKind::Error,
                    format!("Could not choose export path: {error}"),
                );
                return;
            }
        };
        let live = file
            .path()
            .is_some_and(|path| is_active_collection(path, &collection));
        if live {
            app.toast(
                ToastKind::Error,
                format!(
                    "{} is the live collection. Choose another file.",
                    save::describe(&file)
                ),
            );
            return;
        }
        start(
            app,
            Request {
                collection,
                media_dir,
                file,
            },
        );
    });
}

/// Starts the export and shows the in-flight message.
fn start(state: &mut AppState, request: Request) {
    state.settings.export.running = true;
    state.toast(
        ToastKind::Success,
        format!(
            "Exporting the collection to {}...",
            save::describe(&request.file)
        ),
    );
    let slot = Arc::clone(&state.settings.export.result);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-export"))
        .spawn(move || {
            let report = write(&request);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(report);
        });
    if let Err(error) = spawned {
        state.settings.export.running = false;
        state.toast(
            ToastKind::Error,
            format!("Could not start the export: {error}"),
        );
    }
}

/// Writes the backup through the same path the CLI uses.
fn write(request: &Request) -> Report {
    let exported = save::write_package(
        &request.file,
        &request.collection,
        |destination| {
            ranki_format::export_colpkg(
                &request.collection,
                &request.media_dir,
                destination,
            )
            .map_err(|error| error.to_string())
        },
    );
    exported
        .map(|()| {
            format!(
                "Exported the collection to {}",
                save::describe(&request.file)
            )
        })
        .map_err(|error| format!("Could not export the collection: {error}"))
}

/// Adopts a finished export. Returns whether the screen changed.
pub fn poll(state: &mut AppState) -> bool {
    let finished = state
        .settings
        .export
        .result
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(report) = finished else {
        return false;
    };
    state.settings.export.running = false;
    match report {
        Ok(message) => state.toast(ToastKind::Success, message),
        Err(message) => state.toast(ToastKind::Error, message),
    }
    true
}

/// True when the chosen file is the live collection, directly or through a
/// link, so an export cannot replace the database with a package.
fn is_active_collection(destination: &Path, collection: &Path) -> bool {
    let resolved = |path: &Path| {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    };
    resolved(destination) == resolved(collection)
}

/// The handle with Anki's package extension on a name that lacks one. Android
/// names the document itself, so only a path can need it.
fn named(file: FileHandle) -> FileHandle {
    let extended = file.path().map(|path| {
        FileHandle::from_path(with_package_extension(path.to_path_buf()))
    });
    extended.unwrap_or(file)
}

/// The package extension Anki's export adds when the name has none.
fn with_package_extension(path: PathBuf) -> PathBuf {
    if path.is_dir() {
        return path.join(FILE_NAME);
    }
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if !extension.is_empty() => path,
        _ => path.with_extension("colpkg"),
    }
}

#[cfg(test)]
mod tests {

    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, Store};

    use super::is_active_collection;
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
            paths: ranki_model::DataPaths::new(dir.path()),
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

    #[test]
    fn the_live_collection_is_never_a_destination() {
        let (dir, state) = launched();
        let collection = &state.options.paths.collection;
        assert!(is_active_collection(collection, collection));
        assert!(!is_active_collection(
            &dir.path().join("backup.colpkg"),
            collection
        ));
    }
}
