//! Export data: a whole-collection `.colpkg` written off the UI thread.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
};

use ranki_format::backup::data_dir;
use rune::{El, FileDialogOptions, Tx};

use crate::{
    app::{State as AppState, ToastKind},
    components::Tone,
    icons,
    theme::{Palette, Style, TEXT_CAPTION, muted_ink},
};

use super::widgets::{button, setting_row};

/// The default file name a collection export offers.
const FILE_NAME: &str = "collection.colpkg";

/// What a finished export leaves for the UI thread.
type Report = Result<String, String>;

/// The export job: whether one is running, and what the last one left for the
/// UI thread.
pub struct Job {
    pub running: bool,
    result: Arc<Mutex<Option<Report>>>,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            running: false,
            result: Arc::new(Mutex::new(None)),
        }
    }
}

/// The paths one export reads from and writes to.
struct Request {
    collection: PathBuf,
    media_dir: PathBuf,
    destination: PathBuf,
    /// What the toasts call the destination. A toast does not break a long
    /// path, so a phone names the file instead.
    label: String,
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
    setting_row(
        compact,
        "Export collection",
        Some("Save every deck, note, and media file as one .colpkg backup."),
        control,
        colors,
    )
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
    // Android refuses the path-based dialog, so the phone writes the package
    // into the one folder it can reach without asking.
    if cfg!(target_os = "android") {
        let destination = default_destination(&collection);
        start(
            state,
            Request {
                collection,
                media_dir,
                destination,
                label: String::from(FILE_NAME),
            },
        );
        return;
    }
    let directory = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let options = FileDialogOptions {
        title: String::from("Export collection"),
        directory: Some(directory),
        file_name: Some(String::from(FILE_NAME)),
        ..FileDialogOptions::default()
    }
    .filter("Anki collection package", &["colpkg"]);
    tx.save_file(options, move |app: &mut AppState, result, _tx| {
        let destination = match result {
            Ok(Some(path)) => with_package_extension(path),
            Ok(None) => return,
            Err(error) => {
                app.toast(
                    ToastKind::Error,
                    format!("Could not choose export path: {error}"),
                );
                return;
            }
        };
        if is_active_collection(&destination, &collection) {
            app.toast(
                ToastKind::Error,
                format!(
                    "{} is the live collection. Choose another file.",
                    destination.display()
                ),
            );
            return;
        }
        let label = destination.display().to_string();
        start(
            app,
            Request {
                collection,
                media_dir,
                destination,
                label,
            },
        );
    });
}

/// The backup path a phone uses: the app's data directory, beside the
/// collection it copies.
fn default_destination(collection: &Path) -> PathBuf {
    data_dir(collection).join(FILE_NAME)
}

/// Starts the export and shows the in-flight message.
fn start(state: &mut AppState, request: Request) {
    state.settings.export.running = true;
    state.toast(
        ToastKind::Success,
        format!("Exporting the collection to {}...", request.label),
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
    ranki_format::export_colpkg(
        &request.collection,
        &request.media_dir,
        &request.destination,
    )
    .map(|()| format!("Exported the collection to {}", request.label))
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
    use std::fs;
    #[cfg(unix)]
    use std::os::unix;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, Store};
    use rune::{Env, Runtime};

    use super::{
        Request, default_destination, is_active_collection, poll,
        with_package_extension, write,
    };
    use crate::app::{Launch, State, ToastKind, View, view as app_view};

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

    fn request(state: &State, destination: &Path) -> Request {
        Request {
            collection: state.options.paths.collection.clone(),
            media_dir: state.options.paths.media_dir.clone(),
            destination: destination.to_path_buf(),
            label: destination.display().to_string(),
        }
    }

    #[test]
    fn an_export_writes_a_colpkg_and_reports_the_path() {
        let (dir, state) = launched();
        let destination = dir.path().join("backup.colpkg");
        let message = write(&request(&state, &destination)).unwrap();

        assert!(message.contains("backup.colpkg"), "{message}");
        let bytes = fs::read(&destination).unwrap();
        assert_eq!(bytes.get(..2), Some(&b"PK"[..]), "not a zip archive");
        assert!(bytes.len() > 512, "package is suspiciously small");
    }

    #[test]
    fn a_phone_export_lands_in_the_app_data_directory() {
        let (dir, state) = launched();
        let destination = default_destination(&state.options.paths.collection);

        assert_eq!(destination, dir.path().join("collection.colpkg"));
        let message = write(&request(&state, &destination)).unwrap();
        assert!(message.contains("collection.colpkg"), "{message}");
        let bytes = fs::read(&destination).unwrap();
        assert_eq!(bytes.get(..2), Some(&b"PK"[..]), "not a zip archive");
    }

    #[test]
    fn a_failed_export_reports_what_went_wrong() {
        let (dir, state) = launched();
        let blocked = dir.path().join("blocked.colpkg");
        fs::create_dir(&blocked).unwrap();
        let message = write(&request(&state, &blocked)).unwrap_err();

        assert!(message.contains("Could not export"), "{message}");
    }

    #[test]
    fn a_finished_job_clears_the_running_flag_and_toasts() {
        let (_dir, mut state) = launched();
        *state.settings.export.result.lock().unwrap() =
            Some(Ok(String::from("Exported the collection to x")));
        state.settings.export.running = true;

        assert!(poll(&mut state));
        assert!(!state.settings.export.running);
        let toast = state.toasts.last().unwrap();
        assert_eq!(toast.kind, ToastKind::Success);
        assert_eq!(toast.text, "Exported the collection to x");
        assert!(!poll(&mut state), "the job reports once");
    }

    #[test]
    fn a_failed_job_toasts_an_error() {
        let (_dir, mut state) = launched();
        *state.settings.export.result.lock().unwrap() =
            Some(Err(String::from("Could not export the collection: nope")));
        state.settings.export.running = true;

        assert!(poll(&mut state));
        assert!(!state.settings.export.running);
        let toast = state.toasts.last().unwrap();
        assert_eq!(toast.kind, ToastKind::Error);
        assert!(toast.text.contains("nope"), "{}", toast.text);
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

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_live_collection_is_refused_too() {
        let (dir, state) = launched();
        let link = dir.path().join("alias.anki2");
        unix::fs::symlink(&state.options.paths.collection, &link).unwrap();
        assert!(is_active_collection(&link, &state.options.paths.collection));
    }

    #[test]
    fn the_destination_gains_the_package_extension_it_lacks() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            with_package_extension(dir.path().join("backup")),
            dir.path().join("backup.colpkg")
        );
        assert_eq!(
            with_package_extension(dir.path().join("backup.colpkg")),
            dir.path().join("backup.colpkg")
        );
        assert_eq!(
            with_package_extension(dir.path().to_path_buf()),
            dir.path().join("collection.colpkg")
        );
    }

    #[test]
    fn the_card_shows_the_export_button_while_idle() {
        let (_dir, state) = launched();
        let mut rt =
            Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|state, tx| state.goto(View::Settings, tx));
        rt.frame(0.2);
        let keys = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.key)
            .collect::<Vec<_>>();
        assert!(keys.iter().any(|key| key == "settings-backup"));
        assert!(keys.iter().any(|key| key == "export-collection"));
        assert!(!keys.iter().any(|key| key == "export-progress"));
    }

    #[test]
    fn a_running_export_replaces_the_button_with_progress() {
        let (_dir, mut state) = launched();
        state.settings.export.running = true;
        let mut rt =
            Runtime::new(state, app_view, (1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|state, tx| state.goto(View::Settings, tx));
        rt.frame(0.2);
        let keys = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.key)
            .collect::<Vec<_>>();
        assert!(keys.iter().any(|key| key == "export-progress"));
        assert!(!keys.iter().any(|key| key == "export-collection"));
    }
}
