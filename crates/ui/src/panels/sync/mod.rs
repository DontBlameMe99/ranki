#[cfg(test)]
use std::thread;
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

pub use self::actions::{handle, seed_signed_in_for_scene};
pub use self::flow::{adopt_startup, focus, foreground, poll, start};
pub use self::panel::view;

pub fn read_state(state_path: &Path) -> Option<SyncState> {
    SyncState::load(state_path).ok()
}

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
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Account {
    signed_in: bool,
    auto_disabled: bool,
    initialized: bool,
}

impl Account {
    #[must_use]
    pub const fn signed_in(self) -> bool {
        self.signed_in
    }

    pub const fn set_signed_in(&mut self, signed_in: bool) {
        self.signed_in = signed_in;
    }

    #[must_use]
    pub const fn auto_disabled(self) -> bool {
        self.auto_disabled
    }

    pub const fn set_auto_disabled(&mut self, disabled: bool) {
        self.auto_disabled = disabled;
    }

    #[must_use]
    pub const fn initialized(self) -> bool {
        self.initialized
    }

    pub const fn set_initialized(&mut self, initialized: bool) {
        self.initialized = initialized;
    }
}

pub struct State {
    pub username: TextEdit,
    pub password: TextEdit,
    account: Account,
    cancelling: bool,
    owed: bool,
    pub running: Option<SyncActivity>,
    pub media: Option<MediaProgress>,
    pub media_retry: Option<f64>,
    pub media_attempts: u8,
    pub conflict: Option<String>,
    pub error: Option<String>,
    pub last_success: Option<i64>,
    pub sync_run: Arc<SyncRun>,
    pub media_run: Arc<MediaRun>,
    pub conflict_run: Arc<ConflictRun>,
    shared: Arc<Mutex<Shared>>,
    deadline: Option<f64>,
    completed_at: Option<f64>,
    #[cfg(test)]
    worker: Option<thread::JoinHandle<()>>,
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
            account: Account::default(),
            cancelling: false,
            owed: false,
            running: None,
            media: None,
            media_retry: None,
            media_attempts: 0,
            conflict: None,
            error: None,
            last_success: None,
            sync_run: Arc::new(run_sync),
            media_run: Arc::new(run_media),
            conflict_run: Arc::new(run_conflict),
            shared: Arc::new(Mutex::new(Shared::default())),
            deadline: None,
            completed_at: None,
            #[cfg(test)]
            worker: None,
        }
    }

    #[must_use]
    pub const fn signed_in(&self) -> bool {
        self.account.signed_in()
    }

    pub const fn set_signed_in(&mut self, signed_in: bool) {
        self.account.set_signed_in(signed_in);
    }

    #[must_use]
    pub const fn auto_disabled(&self) -> bool {
        self.account.auto_disabled()
    }

    pub const fn set_auto_disabled(&mut self, disabled: bool) {
        self.account.set_auto_disabled(disabled);
    }

    #[must_use]
    pub const fn cancelling(&self) -> bool {
        self.cancelling
    }

    pub const fn set_cancelling(&mut self, cancelling: bool) {
        self.cancelling = cancelling;
    }

    #[must_use]
    pub const fn owed(&self) -> bool {
        self.owed
    }

    pub const fn set_owed(&mut self, owed: bool) {
        self.owed = owed;
    }

    #[must_use]
    pub const fn initialized(&self) -> bool {
        self.account.initialized()
    }

    pub const fn set_initialized(&mut self, initialized: bool) {
        self.account.set_initialized(initialized);
    }

    #[must_use]
    pub const fn busy(&self) -> bool {
        self.running.is_some()
    }

    #[cfg(test)]
    pub fn join_worker(&mut self) -> bool {
        let Some(handle) = self.worker.take() else {
            return false;
        };
        let _ = handle.join();
        true
    }

    pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
        modal::overlays(state, cx, layer);
    }
}

#[cfg(test)]
#[cfg(unix)]
mod fixture {
    use std::path::Path;
    use std::sync::Arc;

    use ranki_model::{DataPaths, Settings, SyncSettings};
    use ranki_storage::Collection;

    use crate::app::{Startup, State as AppState};

    pub(super) fn window(root: &Path) -> AppState {
        let store = Collection::create(&root.join("collection.anki2"))
            .expect("test collection");
        AppState::launch(Startup::new(
            Box::new(store),
            Settings {
                paths: DataPaths::new(root),
                sync: SyncSettings {
                    enabled: true,
                    auto: true,
                    ..SyncSettings::default()
                },
                ..Settings::default()
            },
            Arc::new(|_| Ok(())),
        ))
    }
}
