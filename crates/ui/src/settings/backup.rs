//! Export data: the automatic launch backup and its "Back up now" action.

use ranki_format::backup::{BackupRun, backup, data_dir, latest_backup};
use ranki_model::config::MAX_BACKUP_KEEP;
use rune::{El, Tx};

use crate::{
    app::{State as AppState, ToastKind},
    components::{self, ButtonTone},
    icons,
    theme::{Palette, Style},
};

use super::export;
use super::widgets::{button, card, note, setting_row, stepper, switch};

/// The export data card.
pub(super) fn backup_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let style = Style::new(colors, state.theme());
    let enabled = state.options.backup.enabled;
    let enabled_control = switch(
        "backup-enabled",
        "Back up on launch",
        enabled,
        move |s: &mut AppState, _tx: &mut Tx| set_enabled(s, !enabled),
        colors,
    );

    let keep = state.options.backup.keep;
    let keep_control = stepper(
        "backup-keep",
        keep.to_string(),
        "copies",
        "Keep fewer backups",
        "Keep more backups",
        move |s| set_keep(s, keep.saturating_sub(1)),
        move |s| set_keep(s, keep.saturating_add(1)),
        colors,
    );

    card(
        colors,
        "settings-backup",
        "Export data",
        vec![
            components::card_header(
                colors,
                &icons::ARCHIVE,
                "Export data",
                None,
            ),
            setting_row(
                compact,
                "Back up on launch",
                Some("Copies the collection before anything changes it."),
                enabled_control,
                colors,
            ),
            setting_row(
                compact,
                "Keep backups",
                Some(
                    "Older copies rotate out once this many are kept beside the newest one.",
                ),
                keep_control,
                colors,
            ),
            setting_row(
                compact,
                "Back up now",
                Some(
                    "Writes a copy of the collection without waiting for the next launch.",
                ),
                button(
                    "backup-now",
                    "Back up now",
                    ButtonTone::Neutral,
                    style,
                    None,
                    None,
                    |s: &mut AppState, _tx: &mut Tx| back_up_now(s),
                ),
                colors,
            ),
            export::export_row(state, compact, colors),
            note(
                "The newest copy is ranki_latest.colpkg in the data directory, beside the collection. Media is not included.",
                colors,
                0.0,
            ),
        ],
    )
}

/// Turns the launch backup on or off and saves the choice.
pub fn set_enabled(state: &mut AppState, enabled: bool) {
    if state.options.backup.enabled == enabled {
        return;
    }
    state.options.backup.enabled = enabled;
    persist(state);
}

/// Sets how many older copies a launch keeps, from zero to
/// [`MAX_BACKUP_KEEP`], and saves the choice.
pub fn set_keep(state: &mut AppState, keep: u32) {
    let bounded = keep.min(MAX_BACKUP_KEEP);
    if state.options.backup.keep == bounded {
        return;
    }
    state.options.backup.keep = bounded;
    persist(state);
}

/// Writes a backup now, whatever the launch setting says.
pub fn back_up_now(state: &mut AppState) {
    let latest = latest_backup(data_dir(&state.options.paths.collection));
    match write_now(state) {
        Ok(BackupRun::Skipped) => state.toast(
            ToastKind::Success,
            format!("Already up to date: {}", latest.display()),
        ),
        Ok(BackupRun::Written(_)) => state.toast(
            ToastKind::Success,
            format!("Backed up to {}", latest.display()),
        ),
        Err(error) => {
            state
                .toast(ToastKind::Error, format!("Could not back up: {error}"));
        }
    }
}

fn write_now(state: &AppState) -> Result<BackupRun, String> {
    let paths = &state.options.paths;
    backup(
        &paths.collection,
        &paths.media_dir,
        data_dir(&paths.collection),
        state.options.backup.keep,
    )
    .map_err(|error| error.to_string())
}

fn persist(state: &mut AppState) {
    if let Err(error) = state.save_now() {
        state.toast(
            ToastKind::Error,
            format!("Could not save backup settings: {error}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Arc, Mutex};

    use ranki_model::config::MAX_BACKUP_KEEP;
    use ranki_model::{DataPaths, Settings};

    use super::{back_up_now, set_enabled, set_keep};
    use crate::app::{Launch, State, ToastKind};

    type Saves = Arc<Mutex<Vec<Settings>>>;

    fn seeded() -> (tempfile::TempDir, State) {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = DataPaths::new(dir.path());
        let store = ranki_storage::Collection::create(&paths.collection)
            .expect("create");
        let state = State::launch(Launch {
            store: Box::new(store),
            options: Settings {
                paths,
                ..Settings::default()
            },
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        (dir, state)
    }

    fn saving_seeded() -> (tempfile::TempDir, State, Saves) {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = DataPaths::new(dir.path());
        let store = ranki_storage::Collection::create(&paths.collection)
            .expect("create");
        let saved: Saves = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&saved);
        let state = State::launch(Launch {
            store: Box::new(store),
            options: Settings {
                paths,
                ..Settings::default()
            },
            save_settings: Arc::new(move |settings| {
                sink.lock()
                    .map_err(|error| error.to_string())?
                    .push(settings.clone());
                Ok(())
            }),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        (dir, state, saved)
    }

    #[test]
    fn the_toggle_and_the_stepper_save_the_backup_settings() {
        let (_dir, mut state, saved) = saving_seeded();

        set_enabled(&mut state, false);
        set_keep(&mut state, 4);

        assert!(!state.options.backup.enabled);
        assert_eq!(state.options.backup.keep, 4);
        let written = saved.lock().expect("saves");
        assert_eq!(written.len(), 2, "each change saves once");
        assert_eq!(
            written.last().map(|settings| settings.backup.keep),
            Some(4)
        );
    }

    #[test]
    fn the_kept_copies_stay_inside_the_configured_range() {
        let (_dir, mut state) = seeded();

        set_keep(&mut state, 0);
        assert_eq!(state.options.backup.keep, 0);

        set_keep(&mut state, MAX_BACKUP_KEEP.saturating_add(5));
        assert_eq!(state.options.backup.keep, MAX_BACKUP_KEEP);
    }

    #[test]
    fn backing_up_now_writes_the_newest_copy_beside_the_collection() {
        let (dir, mut state) = seeded();

        back_up_now(&mut state);

        assert!(dir.path().join("ranki_latest.colpkg").is_file());
        let toast = state.toasts.last().expect("toast");
        assert_eq!(toast.kind, ToastKind::Success);
        assert!(toast.text.starts_with("Backed up to "), "{}", toast.text);
    }

    #[test]
    fn a_failed_backup_reports_instead_of_panicking() {
        let (dir, mut state) = seeded();
        // A directory where the newest copy belongs makes every write fail.
        fs::create_dir(dir.path().join("ranki_latest.colpkg"))
            .expect("blocking directory");

        back_up_now(&mut state);

        let toast = state.toasts.last().expect("toast");
        assert_eq!(toast.kind, ToastKind::Error);
        assert!(
            toast.text.starts_with("Could not back up: "),
            "{}",
            toast.text
        );
    }
}
