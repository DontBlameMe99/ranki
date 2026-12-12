//! `AnkiWeb` sync: sign-in, progress, conflicts, and the state file.

mod actions;
mod flow;
mod job;
mod keyfile;
mod modal;
mod outcome;
mod panel;

use std::path::Path;
use std::sync::{Arc, Mutex};

use ranki_sync::{MediaProgress, SyncState};
use rune::{Cx, El, TextEdit};

use crate::app::State as AppState;

use self::job::{
    ConflictRun, MediaRun, Shared, SyncRun, run_conflict, run_media, run_sync,
};

pub use self::actions::{
    handle, seed_running_for_scene, seed_signed_in_for_scene,
};
pub use self::flow::{adopt_startup, focus, foreground, poll, start};
pub use self::modal::{rail_status, tab_strip};
pub use self::panel::view;

/// Reads the local sync state without changing it.
pub fn read_state(state_path: &Path) -> Option<SyncState> {
    SyncState::load(state_path).ok()
}

/// The step a running sync is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncActivity {
    SigningIn,
    Syncing,
    KeepingLocal,
    KeepingRemote,
    DownloadingMedia,
}

impl SyncActivity {
    pub const fn label(self) -> &'static str {
        match self {
            Self::SigningIn => "Signing in and syncing",
            Self::Syncing => "Syncing with AnkiWeb",
            Self::KeepingLocal => "Keeping the local copy",
            Self::KeepingRemote => "Keeping the AnkiWeb copy",
            Self::DownloadingMedia => "Downloading media",
        }
    }

    /// The short form for the rail and the tab strip, where the full step
    /// would crowd out the Cancel button.
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::SigningIn => "Signing in",
            Self::Syncing => "Syncing",
            Self::KeepingLocal => "Keeping this device copy",
            Self::KeepingRemote => "Keeping the AnkiWeb copy",
            Self::DownloadingMedia => "Downloading media",
        }
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    reason = "each flag is a separate sync precondition"
)]
#[must_use]
pub const fn should_auto_sync(
    enabled: bool,
    auto: bool,
    signed_in: bool,
    busy: bool,
    conflicted: bool,
) -> bool {
    enabled && auto && signed_in && !busy && !conflicted
}

/// Window-local sync state. The background thread writes only to `shared`.
#[expect(
    clippy::struct_excessive_bools,
    reason = "these independent flags mirror the sync client's own state"
)]
pub struct State {
    pub username: TextEdit,
    pub password: TextEdit,
    pub signed_in: bool,
    /// Set when a configured key file cannot supply a usable key.
    pub auto_disabled: bool,
    pub running: Option<SyncActivity>,
    pub media: Option<MediaProgress>,
    /// When the next media attempt falls due after a failure.
    pub media_retry: Option<f64>,
    /// Media attempts made since the last success.
    pub media_attempts: u8,
    pub conflict: Option<String>,
    /// A cancel was asked for and the worker has not answered yet.
    pub cancelling: bool,
    /// Failure from the last attempt, kept after the toast fades.
    pub error: Option<String>,
    pub last_success: Option<i64>,
    pub sync_run: Arc<SyncRun>,
    pub media_run: Arc<MediaRun>,
    pub conflict_run: Arc<ConflictRun>,
    shared: Arc<Mutex<Shared>>,
    deadline: Option<f64>,
    completed_at: Option<f64>,
    /// A return to the app still owes a sync, held back by a run in flight or
    /// an import.
    owed: bool,
    initialized: bool,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    #[must_use]
    pub fn new() -> Self {
        Self {
            username: TextEdit::new(""),
            password: TextEdit::new(""),
            signed_in: false,
            auto_disabled: false,
            running: None,
            media: None,
            media_retry: None,
            media_attempts: 0,
            conflict: None,
            cancelling: false,
            error: None,
            last_success: None,
            sync_run: Arc::new(run_sync),
            media_run: Arc::new(run_media),
            conflict_run: Arc::new(run_conflict),
            shared: Arc::new(Mutex::new(Shared::default())),
            deadline: None,
            completed_at: None,
            owed: false,
            initialized: false,
        }
    }

    #[must_use]
    pub const fn busy(&self) -> bool {
        self.running.is_some()
    }

    #[expect(
        clippy::unused_self,
        clippy::too_many_arguments,
        reason = "the overlay contract keeps &self and passes state, context, and layer"
    )]
    pub fn overlays(
        &self,
        state: &AppState,
        cx: &mut Cx<AppState>,
        layer: &mut Vec<El>,
    ) {
        modal::overlays(state, cx, layer);
    }
}

#[cfg(test)]
#[cfg(unix)]
mod fixture {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use ranki_model::{DataPaths, Settings, SyncSettings};
    use ranki_storage::Collection;

    use crate::app::{Launch, State as AppState};

    /// A window on a fresh collection, with sync and auto sync turned on.
    pub(super) fn window(root: &Path) -> AppState {
        let store = Collection::create(&root.join("collection.anki2"))
            .expect("test collection");
        AppState::launch(Launch {
            store: Box::new(store),
            options: Settings {
                paths: DataPaths::new(root),
                sync: SyncSettings {
                    enabled: true,
                    auto: true,
                    ..SyncSettings::default()
                },
                ..Settings::default()
            },
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        })
    }
}
