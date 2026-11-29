//! `AnkiWeb` sync: sign-in, progress, conflicts, and the state file.

use std::{
    env,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ranki_model::{DataPaths, read_sync_key, valid_sync_key};
use ranki_sync::{
    Credentials, HttpTransport, MediaProgress, MediaProgressFn, SyncClient,
    SyncError, SyncOutcome, SyncState, TransportConfig, clear_host_key,
    set_host_key,
};
use rune::tok::TextStyle;
use rune::{Cx, El, TextEdit, Tx, col, el, row, text};
use rune_kit as kit;

use crate::{
    app::{self, State as AppState, ToastKind, UiAction, View},
    browse,
    components::{self, ButtonTone},
    icons, statistics,
    theme::{
        self, Palette, SPACE_BLOCK, SPACE_GROUP, SPACE_RELATED, SPACE_SECTION,
        Style, alpha,
    },
};

/// Reads the local sync state without changing it.
pub fn read_state(state_path: &Path) -> Option<SyncState> {
    SyncState::load(state_path).ok()
}

/// The step a running sync is on, shown in place of the panel's actions.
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

/// Injectable collection sync runner, matching the old window's test seam.
pub type SyncRun = dyn Fn(&Path, &Path, &Path, u8, u64) -> Result<SyncOutcome, String>
    + Send
    + Sync;

/// Injectable media refresh runner.
pub type MediaRun = dyn Fn(&Path, &Path, &Path, u8, u64, MediaProgressFn) -> Result<(), String>
    + Send
    + Sync;

/// Short age of a stored sync timestamp, for the panel and status text.
#[expect(
    clippy::integer_division,
    reason = "status labels bucket whole hours and days"
)]
pub fn relative_time(now: i64, timestamp: i64) -> String {
    let elapsed = now.saturating_sub(timestamp).max(0);
    if elapsed < 60 {
        return String::from("just now");
    }
    if elapsed < 3_600 {
        let seconds = i32::try_from(elapsed).unwrap_or(i32::MAX);
        return format!(
            "{} ago",
            theme::interval_label(seconds.saturating_neg())
        );
    }
    if elapsed < 86_400 {
        return format!("{}h ago", elapsed / 3_600);
    }
    let days = i32::try_from(elapsed / 86_400).unwrap_or(i32::MAX);
    format!("{} ago", theme::interval_label(days))
}

#[derive(Clone, Debug)]
enum Job {
    SignIn {
        username: String,
        password: String,
    },
    Sync {
        signed_in: bool,
        quiet: bool,
        fallback_conflict: Option<String>,
    },
    Conflict {
        keep_local: bool,
        fallback_conflict: Option<String>,
    },
    Media,
}

impl Job {
    const fn activity(&self) -> SyncActivity {
        match self {
            Self::SignIn { .. } => SyncActivity::SigningIn,
            Self::Sync { .. } => SyncActivity::Syncing,
            Self::Conflict {
                keep_local: true, ..
            } => SyncActivity::KeepingLocal,
            Self::Conflict { .. } => SyncActivity::KeepingRemote,
            Self::Media => SyncActivity::DownloadingMedia,
        }
    }
}

#[derive(Debug)]
enum JobResult {
    SignIn {
        username: String,
        result: Result<SyncOutcome, String>,
    },
    Outcome {
        result: Result<SyncOutcome, String>,
        signed_in: bool,
        quiet: bool,
        fallback_conflict: Option<String>,
    },
    Media {
        result: Result<(), String>,
    },
    Failure {
        error: String,
    },
}

#[derive(Default)]
struct Shared {
    activity: Option<SyncActivity>,
    media: Option<MediaProgress>,
    result: Option<JobResult>,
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
    pub conflict: Option<String>,
    /// Failure from the last attempt, kept after the toast fades.
    pub error: Option<String>,
    pub last_success: Option<i64>,
    pub sync_run: Arc<SyncRun>,
    pub media_run: Arc<MediaRun>,
    shared: Arc<Mutex<Shared>>,
    deadline: Option<f64>,
    completed_at: Option<f64>,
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
            conflict: None,
            error: None,
            last_success: None,
            sync_run: Arc::new(run_sync),
            media_run: Arc::new(run_media),
            shared: Arc::new(Mutex::new(Shared::default())),
            deadline: None,
            completed_at: None,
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
    pub const fn overlays(
        &self,
        _state: &AppState,
        _cx: &mut Cx<AppState>,
        _layer: &mut Vec<El>,
    ) {
    }
}

/// Poll interval while a background job runs.
const POLL_SECONDS: f64 = 0.1;

fn shared(lock: &Arc<Mutex<Shared>>) -> MutexGuard<'_, Shared> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn initialize(state: &mut AppState) {
    if state.sync.initialized {
        return;
    }
    let file_key = state
        .options
        .sync
        .hkey_file
        .as_deref()
        .and_then(read_sync_key);
    let key_file_invalid =
        state.options.sync.hkey_file.is_some() && file_key.is_none();
    let configured = env::var("RANKI_SYNC_HKEY")
        .ok()
        .and_then(|key| valid_sync_key(&key).then_some(key))
        .or(file_key);
    let has_configured = configured.is_some();
    let mut key_usable = !key_file_invalid;
    state.sync.auto_disabled = key_file_invalid;
    if let Some(key) = configured
        && let Err(error) = set_host_key(&state.options.paths.sync_state, &key)
    {
        key_usable = false;
        state.sync.auto_disabled = true;
        state.sync.error =
            Some(format!("Cannot use the configured sync key: {error}"));
    }
    let stored = read_state(&state.options.paths.sync_state);
    state.sync.signed_in = key_usable
        && (has_configured
            || stored
                .as_ref()
                .is_some_and(|entry| !entry.host_key.is_empty()));
    state.sync.last_success = stored.and_then(|entry| entry.last_success);
    state.sync.initialized = true;
}

fn reject_key(state: &mut AppState) {
    state.sync.auto_disabled = true;
    state.sync.error =
        Some(String::from("Auto sync is off: AnkiWeb rejected the key"));
    if let Ok(mut guard) = state.startup_sync_result.lock() {
        *guard = Some(SyncOutcome::RetryLater {
            reason: SyncError::Auth.to_string(),
        });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
fn build_client(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
) -> Result<SyncClient<HttpTransport>, String> {
    let transport = HttpTransport::with_config(
        ranki_sync::DEFAULT_ENDPOINT,
        TransportConfig {
            retry_policy: ranki_sync::RetryPolicy {
                retries,
                backoff: Duration::from_millis(backoff_ms),
            },
            ..TransportConfig::default()
        },
    );
    SyncClient::new(transport, collection, media_dir, state_path)
        .map_err(|error| error.to_string())
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
fn run_sync(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
) -> Result<SyncOutcome, String> {
    let mut client =
        build_client(collection, media_dir, state_path, retries, backoff_ms)?;
    client.sync(None).map_err(|error| error.to_string())
}

const fn conflict_outcome(keep_local: bool) -> SyncOutcome {
    if keep_local {
        SyncOutcome::Uploaded
    } else {
        SyncOutcome::Downloaded
    }
}

fn apply_conflict(
    client: &mut SyncClient<HttpTransport>,
    keep_local: bool,
) -> ranki_sync::Result<()> {
    if keep_local {
        client.full_upload()
    } else {
        client.full_download()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the runner seam mirrors the sync client's path and retry inputs"
)]
fn run_media(
    collection: &Path,
    media_dir: &Path,
    state_path: &Path,
    retries: u8,
    backoff_ms: u64,
    progress: MediaProgressFn,
) -> Result<(), String> {
    let mut client =
        build_client(collection, media_dir, state_path, retries, backoff_ms)?;
    client.set_media_progress(progress);
    client.sync_media().map_err(|error| error.to_string())
}

#[expect(
    clippy::too_many_arguments,
    reason = "the job carries paths, retry settings, and shared progress slots"
)]
fn run_job(
    job: Job,
    paths: &DataPaths,
    retries: u8,
    backoff_ms: u64,
    slot: &Arc<Mutex<Shared>>,
    sync_run: &Arc<SyncRun>,
    media_run: &Arc<MediaRun>,
) -> JobResult {
    let collection = paths.collection.as_path();
    let media_dir = paths.media_dir.as_path();
    let state_path = paths.sync_state.as_path();
    match job {
        Job::SignIn { username, password } => {
            let outcome = (|| -> Result<SyncOutcome, String> {
                let mut client = build_client(
                    collection, media_dir, state_path, retries, backoff_ms,
                )?;
                client
                    .login(&Credentials::new(username.clone(), password))
                    .map_err(|error| error.to_string())?;
                client.sync(None).map_err(|error| error.to_string())
            })();
            JobResult::SignIn {
                username,
                result: outcome,
            }
        }
        Job::Sync {
            signed_in,
            quiet,
            fallback_conflict,
        } => JobResult::Outcome {
            result: (*sync_run)(
                collection, media_dir, state_path, retries, backoff_ms,
            ),
            signed_in,
            quiet,
            fallback_conflict,
        },
        Job::Conflict {
            keep_local,
            fallback_conflict,
        } => {
            let result = (|| -> Result<SyncOutcome, String> {
                let mut client = build_client(
                    collection, media_dir, state_path, retries, backoff_ms,
                )?;
                let applied = apply_conflict(&mut client, keep_local);
                applied
                    .map(|()| conflict_outcome(keep_local))
                    .map_err(|error| error.to_string())
            })();
            JobResult::Outcome {
                result,
                signed_in: false,
                quiet: false,
                fallback_conflict,
            }
        }
        Job::Media => {
            let progress_slot = Arc::clone(slot);
            let progress: MediaProgressFn = Arc::new(move |update| {
                shared(&progress_slot).media = Some(update);
            });
            JobResult::Media {
                result: (*media_run)(
                    collection, media_dir, state_path, retries, backoff_ms,
                    progress,
                ),
            }
        }
    }
}

fn spawn_job(state: &mut AppState, job: Job, tx: &mut Tx) {
    if state.sync.busy() {
        return;
    }
    let activity = job.activity();
    let slot = Arc::clone(&state.sync.shared);
    {
        let mut guard = shared(&slot);
        guard.activity = Some(activity);
        guard.media = None;
        guard.result = None;
    }
    state.sync.running = Some(activity);
    state.sync.media = None;
    state.sync.completed_at = None;
    let deadline = state.clock + POLL_SECONDS;
    state.sync.deadline = Some(deadline);
    tx.wake_at(deadline);
    tx.request_poll();

    let paths = state.options.paths.clone();
    let retries = state.options.sync.retries;
    let backoff_ms = state.options.sync.backoff_ms;
    let sync_run = Arc::clone(&state.sync.sync_run);
    let media_run = Arc::clone(&state.sync.media_run);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-sync"))
        .spawn(move || {
            let result = run_job(
                job, &paths, retries, backoff_ms, &slot, &sync_run, &media_run,
            );
            let mut guard = shared(&slot);
            guard.activity = None;
            guard.result = Some(result);
        });
    if let Err(error) = spawned {
        shared(&state.sync.shared).result = Some(JobResult::Failure {
            error: format!("Could not start sync: {error}"),
        });
    }
}

/// Starts the sync the window performs when it opens.
pub fn start(state: &mut AppState, tx: &mut Tx) {
    initialize(state);
    if !state.sync.auto_disabled
        && should_auto_sync(
            state.options.sync.enabled,
            state.options.sync.auto,
            state.sync.signed_in,
            state.sync.busy(),
            state.sync.conflict.is_some(),
        )
    {
        spawn_job(
            state,
            Job::Sync {
                signed_in: false,
                quiet: true,
                fallback_conflict: None,
            },
            tx,
        );
    }
}

/// Adopts the result of the sync the command line started before the window.
pub fn adopt_startup(state: &mut AppState) {
    initialize(state);
    if state.sync_at_startup {
        return;
    }
    let startup = state
        .startup_sync_result
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(outcome) = startup else {
        return;
    };
    if outcome.is_settled()
        && let Some(stamp) = read_state(&state.options.paths.sync_state)
            .and_then(|s| s.last_success)
    {
        state.sync.last_success = Some(stamp);
    }
    match outcome {
        SyncOutcome::Disabled => {
            state.sync.error =
                Some(String::from("Signed in, but sync did not start"));
        }
        SyncOutcome::Conflict { reason } => state.sync.conflict = Some(reason),
        SyncOutcome::RetryLater { reason } => {
            if reason == SyncError::Auth.to_string() {
                reject_key(state);
            } else {
                state.sync.error = Some(sync_error(&reason));
            }
        }
        SyncOutcome::NoChanges
        | SyncOutcome::Uploaded
        | SyncOutcome::Downloaded => {}
    }
}

/// Reports background progress and wakes the frame that ends it.
pub fn poll(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let (activity, media, result) = {
        let mut guard = shared(&state.sync.shared);
        (guard.activity, guard.media, guard.result.take())
    };
    let mut changed = false;
    if activity != state.sync.running {
        state.sync.running = activity;
        changed = true;
    }
    if media != state.sync.media {
        state.sync.media = media;
        changed = true;
    }
    if let Some(job) = result {
        state.sync.completed_at = Some(now);
        state.sync.deadline = None;
        finish(state, job, tx);
        tx.request_poll();
        return true;
    }
    if state.sync.deadline.is_some_and(|due| now >= due) {
        let due = now + POLL_SECONDS;
        state.sync.deadline = Some(due);
        tx.wake_at(due);
    }
    changed
}

fn finish(state: &mut AppState, result: JobResult, tx: &mut Tx) {
    state.sync.running = None;
    state.sync.media = None;
    match result {
        JobResult::SignIn { username, result } => {
            if let Err(error) = &result {
                let message = format!("AnkiWeb sign-in failed: {error}");
                state.sync.error = Some(message.clone());
                state.toast(ToastKind::Error, message);
                return;
            }
            state.sync.signed_in = true;
            state.sync.auto_disabled = false;
            state.options.sync.enabled = true;
            state.options.sync.username = Some(username);
            state.sync.password.clear();
            apply_outcome(state, &result, true, false, None, tx);
            if let Err(error) = (state.save_settings)(&state.options) {
                state.toast(
                    ToastKind::Error,
                    format!("Could not save sync setting: {error}"),
                );
            }
        }
        JobResult::Outcome {
            result,
            signed_in,
            quiet,
            fallback_conflict,
        } => apply_outcome(
            state,
            &result,
            signed_in,
            quiet,
            fallback_conflict,
            tx,
        ),
        JobResult::Media { result } => match result {
            Ok(()) => {}
            Err(error) => {
                let message = media_sync_error(&error);
                state.sync.error = Some(message.clone());
                if error == SyncError::Auth.to_string() {
                    reject_key(state);
                }
                state.toast(ToastKind::Error, message);
            }
        },
        JobResult::Failure { error } => {
            state.sync.error = Some(error.clone());
            state.toast(ToastKind::Error, error);
        }
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    reason = "quiet and signed in describe separate sync states"
)]
fn apply_outcome(
    state: &mut AppState,
    result: &Result<SyncOutcome, String>,
    signed_in: bool,
    quiet: bool,
    fallback_conflict: Option<String>,
    tx: &mut Tx,
) {
    if let Ok(outcome) = result
        && let Ok(mut guard) = state.startup_sync_result.lock()
    {
        *guard = Some(outcome.clone());
    }
    state.sync.conflict = None;
    state.sync.error = match result {
        Err(error) => Some(sync_error(error)),
        Ok(SyncOutcome::RetryLater { reason }) => Some(sync_error(reason)),
        Ok(_) => None,
    };
    if result
        .as_ref()
        .err()
        .is_some_and(|error| *error == SyncError::Auth.to_string())
    {
        reject_key(state);
    }
    if result.as_ref().is_ok_and(SyncOutcome::is_settled)
        && let Some(stamp) = read_state(&state.options.paths.sync_state)
            .and_then(|s| s.last_success)
    {
        state.sync.last_success = Some(stamp);
    }
    let (kind, message) = match result {
        Ok(outcome) => {
            if let SyncOutcome::Conflict { reason } = outcome {
                state.sync.conflict = Some(reason.clone());
            }
            if signed_in {
                sync_message(outcome)
            } else {
                refresh_message(outcome)
            }
        }
        Err(error) => (
            ToastKind::Error,
            if signed_in {
                format!("Signed in, but sync failed: {error}")
            } else {
                format!("Sync failed: {error}")
            },
        ),
    };
    let remaining = retained_conflict(result, fallback_conflict);
    if state.sync.conflict.is_none() {
        state.sync.conflict = remaining;
    }
    let needs_attention = match result {
        Err(_)
        | Ok(SyncOutcome::Conflict { .. } | SyncOutcome::RetryLater { .. }) => {
            true
        }
        Ok(_) => false,
    };
    if !quiet || needs_attention {
        state.toast(kind, message);
    }
    if matches!(result, Ok(SyncOutcome::Downloaded)) {
        reopen_store(state, tx);
    }
    if state.sync.signed_in
        && result.as_ref().is_ok_and(SyncOutcome::is_settled)
    {
        spawn_job(state, Job::Media, tx);
    }
}

fn sync_message(outcome: &SyncOutcome) -> (ToastKind, String) {
    match outcome {
        SyncOutcome::Disabled => (
            ToastKind::Error,
            String::from("Signed in, but sync did not start"),
        ),
        SyncOutcome::NoChanges => (
            ToastKind::Success,
            String::from("Signed in. AnkiWeb is up to date"),
        ),
        SyncOutcome::Uploaded => (
            ToastKind::Success,
            String::from("Signed in. Collection uploaded"),
        ),
        SyncOutcome::Downloaded => (
            ToastKind::Success,
            String::from("Signed in. Collection downloaded"),
        ),
        SyncOutcome::Conflict { reason } => (
            ToastKind::Error,
            format!("Signed in. Sync needs a manual choice: {reason}"),
        ),
        SyncOutcome::RetryLater { reason } => (
            ToastKind::Error,
            format!("Signed in. Sync failed: {reason}. Use Sync now to retry"),
        ),
    }
}

fn refresh_message(outcome: &SyncOutcome) -> (ToastKind, String) {
    match outcome {
        SyncOutcome::Disabled => {
            (ToastKind::Error, String::from("Sync did not start"))
        }
        SyncOutcome::NoChanges => {
            (ToastKind::Success, String::from("Already up to date"))
        }
        SyncOutcome::Uploaded => {
            (ToastKind::Success, String::from("Collection uploaded"))
        }
        SyncOutcome::Downloaded => {
            (ToastKind::Success, String::from("Collection downloaded"))
        }
        SyncOutcome::Conflict { reason } => (
            ToastKind::Error,
            format!("Sync needs a manual choice: {reason}"),
        ),
        SyncOutcome::RetryLater { reason } => (
            ToastKind::Error,
            format!("Sync failed: {reason}. Use Sync now to retry"),
        ),
    }
}

fn sync_error(error: &str) -> String {
    format!("Sync failed: {error}")
}

fn media_sync_error(error: &str) -> String {
    format!("Media sync failed: {error}")
}

fn retained_conflict(
    result: &Result<SyncOutcome, String>,
    fallback: Option<String>,
) -> Option<String> {
    if result.is_err() || matches!(result, Ok(SyncOutcome::RetryLater { .. })) {
        fallback
    } else {
        None
    }
}

/// Rebinds the store so the downloaded collection is what later writes touch.
fn reopen_store(state: &mut AppState, tx: &mut Tx) {
    let review_active = state.view == View::Review;
    state.store = Box::new(ranki_storage::ReopeningCollection::new(
        &state.options.paths.collection,
    ));
    state.reload_collection();
    if review_active {
        app::dispatch(state, UiAction::EndSession, tx);
        state.toast(
            ToastKind::Success,
            "Collection downloaded. The study session ended because its cards changed.",
        );
        state.persist_ui();
        return;
    }
    if state.view == View::Browse {
        browse::refresh(state);
    }
    if state.view == View::Statistics {
        statistics::refresh(state, tx);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::wildcard_enum_match_arm,
    reason = "screen handlers own the action and only match the sync variants"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    initialize(state);
    match action {
        UiAction::SyncNow => start_sync(state, false, None, tx),
        UiAction::ToggleAutoSync => toggle_auto_sync(state),
        _ => {}
    }
}

fn toggle_auto_sync(state: &mut AppState) {
    if state.sync.busy() || !state.sync.signed_in || state.sync.auto_disabled {
        return;
    }
    let previous = state.options.sync.auto;
    state.options.sync.auto = !previous;
    if let Err(error) = (state.save_settings)(&state.options) {
        state.options.sync.auto = previous;
        state.toast(
            ToastKind::Error,
            format!("Could not save sync setting: {error}"),
        );
    }
}

fn sign_out(state: &mut AppState) {
    if state.sync.busy() {
        return;
    }
    if let Err(error) = clear_host_key(&state.options.paths.sync_state) {
        state.toast(ToastKind::Error, format!("Could not sign out: {error}"));
        return;
    }
    state.sync.signed_in = false;
    state.sync.auto_disabled = false;
    state.sync.error = None;
    state.options.sync.enabled = false;
    state.options.sync.username = None;
    state.sync.username.clear();
    state.sync.password.clear();
    if let Err(error) = (state.save_settings)(&state.options) {
        state.toast(
            ToastKind::Error,
            format!("Signed out, but could not save settings: {error}"),
        );
    } else {
        state.toast(ToastKind::Success, "Signed out of AnkiWeb");
    }
}

fn sign_in(state: &mut AppState, tx: &mut Tx) {
    let username = state.sync.username.text.trim().to_owned();
    let password = state.sync.password.text.clone();
    if username.is_empty() || password.is_empty() {
        state.toast(
            ToastKind::Error,
            "Enter your AnkiWeb username and password",
        );
        return;
    }
    spawn_job(state, Job::SignIn { username, password }, tx);
}

#[expect(
    clippy::too_many_arguments,
    reason = "a sync request carries quiet mode and a fallback conflict"
)]
fn start_sync(
    state: &mut AppState,
    quiet: bool,
    fallback_conflict: Option<String>,
    tx: &mut Tx,
) {
    if state.sync.busy() || !state.sync.signed_in {
        return;
    }
    spawn_job(
        state,
        Job::Sync {
            signed_in: false,
            quiet,
            fallback_conflict,
        },
        tx,
    );
}

fn resolve_conflict(state: &mut AppState, keep_local: bool, tx: &mut Tx) {
    if state.sync.busy() {
        return;
    }
    let fallback_conflict = state.sync.conflict.clone();
    spawn_job(
        state,
        Job::Conflict {
            keep_local,
            fallback_conflict,
        },
        tx,
    );
}

pub fn view(state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = state.kit();
    let sync = &state.sync;
    let signed_in = sync.signed_in;
    let busy = sync.busy();
    let body = sync_body(state, style, &kit);
    let mut column = col().gap(SPACE_RELATED).child(body);
    if let Some(error) = sync.error.as_deref()
        && !busy
    {
        column = column.child(
            text(error)
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.red)
                .wrap(),
        );
    }
    let mut header = row()
        .items_center()
        .gap(SPACE_RELATED)
        .child(components::icon(&icons::CLOCK, 18.0, colors.mauve))
        .child(
            text("AnkiWeb sync")
                .font(TextStyle::new(18.0, 700.0))
                .color(colors.text)
                .grow(1.0),
        );
    if signed_in && !busy {
        header = header.child(
            components::button(style, ButtonTone::Neutral, "Sign out")
                .key("sync-sign-out")
                .on_press(|s: &mut AppState| sign_out(s)),
        );
    }
    components::panel(colors)
        .key("settings-sync")
        .child(header)
        .child(column)
}

fn sync_body(state: &AppState, style: Style, kit: &kit::Kit) -> El {
    let colors = style.colors;
    let sync = &state.sync;
    let signed_in = sync.signed_in;

    if let Some(activity) = sync.running {
        return activity_pill(activity, sync.media, colors);
    }
    if !signed_in {
        return col()
            .gap(SPACE_BLOCK)
            .child(status_line(
                "Sign in to keep this collection in step with AnkiWeb.",
                colors,
            ))
            .child(input_field("Username", &sync.username, false, kit))
            .child(input_field("Password", &sync.password, true, kit))
            .child(
                row().child(
                    components::button(style, ButtonTone::Primary, "Sign in")
                        .key("sync-sign-in")
                        .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                            sign_in(s, tx);
                        }),
                ),
            );
    }
    if let Some(reason) = sync.conflict.as_deref() {
        return conflict_card(reason, style);
    }
    let last = sync.last_success.map_or_else(
        || String::from("Not synced yet"),
        |stamp| format!("Last synced {}", relative_time(now_secs(), stamp)),
    );
    let detail = status_line(last, colors).grow(1.0).min_w(160.0);
    row()
        .items_center()
        .justify_between()
        .gap(SPACE_SECTION)
        .child(detail)
        .child(
            row()
                .items_center()
                .gap(SPACE_RELATED)
                .child(
                    kit::Switch::new(
                        state.options.sync.auto && !sync.auto_disabled,
                    )
                    .label("Auto sync")
                    .on_toggle_tx(|s: &mut AppState, tx: &mut Tx| {
                        app::dispatch(s, UiAction::ToggleAutoSync, tx);
                    })
                    .build(kit),
                )
                .child(
                    components::button(style, ButtonTone::Neutral, "Sync now")
                        .key("sync-now")
                        .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                            start_sync(s, false, None, tx);
                        }),
                ),
        )
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .try_into()
        .unwrap_or(0)
}

fn status_line(message: impl Into<String>, colors: Palette) -> El {
    text(message)
        .font(TextStyle::new(13.0, 400.0))
        .color(colors.subtext)
        .wrap()
}

#[expect(
    clippy::too_many_arguments,
    reason = "a text field is defined by its label, edit buffer, secrecy, and kit"
)]
fn input_field(
    label: &'static str,
    edit: &TextEdit,
    secure: bool,
    kit: &kit::Kit,
) -> El {
    let mut input = kit::TextInput::new(edit)
        .label(label)
        .placeholder(if secure {
            "AnkiWeb password"
        } else {
            "AnkiWeb username"
        })
        .width(None)
        .on_edit(move |s: &mut AppState| {
            if secure {
                &mut s.sync.password
            } else {
                &mut s.sync.username
            }
        });
    if secure {
        input = input.secure();
    }
    kit::Field::new()
        .label(label)
        .control(input.build(kit))
        .build(kit)
}

fn activity_text(
    activity: SyncActivity,
    media: Option<MediaProgress>,
) -> String {
    let mut label = activity.label().to_owned();
    if let Some(progress) = media.filter(|progress| progress.total > 0) {
        label = format!("{} ({} of {})", label, progress.done, progress.total);
    }
    format!("{label}...")
}

fn activity_pill(
    activity: SyncActivity,
    media: Option<MediaProgress>,
    colors: Palette,
) -> El {
    row()
        .key("sync-panel-activity")
        .items_center()
        .gap(SPACE_GROUP)
        .child(el().size(8.0, 8.0).radius(4.0).fill(colors.mauve))
        .child(
            text(activity_text(activity, media))
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.text),
        )
}

fn conflict_card(reason: &str, style: Style) -> El {
    col()
        .gap(SPACE_RELATED)
        .padding(SPACE_BLOCK)
        .radius(16.0)
        .fill(alpha(style.colors.peach, 0.12))
        .border(1.0, alpha(style.colors.peach, 0.4))
        .child(
            row()
                .items_center()
                .gap(SPACE_GROUP)
                .child(el().size(8.0, 8.0).radius(4.0).fill(style.colors.peach))
                .child(
                    text("Sync conflict")
                        .font(TextStyle::new(14.0, 600.0))
                        .color(style.colors.text),
                ),
        )
        .child(
            text(capitalized(reason))
                .font(TextStyle::new(13.0, 400.0))
                .color(style.colors.text)
                .wrap(),
        )
        .child(status_line(
            "Choose the copy to keep. The other one is replaced.",
            style.colors,
        ))
        .child(
            row()
                .gap(SPACE_RELATED)
                .child(
                    components::button(
                        style,
                        ButtonTone::Primary,
                        "Keep remote",
                    )
                    .key("sync-keep-remote")
                    .on_press_tx(
                        |s: &mut AppState, tx: &mut Tx| {
                            resolve_conflict(s, false, tx);
                        },
                    ),
                )
                .child(
                    components::button(
                        style,
                        ButtonTone::Neutral,
                        "Keep local",
                    )
                    .key("sync-keep-local")
                    .on_press_tx(
                        |s: &mut AppState, tx: &mut Tx| {
                            resolve_conflict(s, true, tx);
                        },
                    ),
                ),
        )
}

fn capitalized(reason: &str) -> String {
    let mut characters = reason.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use ranki_model::{DataPaths, Settings, SyncSettings};
    use ranki_storage::Collection;

    use super::{adopt_startup, apply_outcome, initialize, read_state};
    use crate::app::{Launch, State as AppState};
    use ranki_sync::{SyncError, SyncOutcome};
    use rune::Tx;

    fn state(root: &Path) -> AppState {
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
        })
    }

    #[test]
    fn configured_key_file_signs_the_window_in() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("hkey");
        fs::write(&path, "file-key").expect("write key");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("private key");
        let mut state = state(directory.path());
        state.options.sync.hkey_file = Some(path);

        initialize(&mut state);

        assert!(state.sync.signed_in);
        assert!(!state.sync.auto_disabled);
        assert_eq!(
            read_state(&state.options.paths.sync_state)
                .expect("sync state")
                .host_key,
            "file-key"
        );
    }

    #[test]
    fn invalid_key_file_disables_auto_sync_without_a_stored_key_fallback() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("hkey");
        fs::write(&path, "two lines\nsecond").expect("write key");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("private key");
        let mut state = state(directory.path());
        ranki_sync::set_host_key(&state.options.paths.sync_state, "old-key")
            .expect("stored key");
        state.options.sync.hkey_file = Some(path);

        initialize(&mut state);

        assert!(!state.sync.signed_in);
        assert!(state.sync.auto_disabled);
        assert_eq!(
            read_state(&state.options.paths.sync_state)
                .expect("sync state")
                .host_key,
            "old-key"
        );
    }

    #[test]
    fn auth_rejection_marks_the_result_for_the_command_line() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = state(directory.path());
        state.sync.signed_in = true;
        let mut tx = Tx::default();

        apply_outcome(
            &mut state,
            &Err(SyncError::Auth.to_string()),
            true,
            true,
            None,
            &mut tx,
        );

        assert!(state.sync.auto_disabled);
        let startup = state
            .startup_sync_result
            .lock()
            .expect("startup result lock");
        assert!(matches!(*startup, Some(SyncOutcome::RetryLater { .. })));
    }

    #[test]
    fn adopted_auth_failure_disables_auto_sync() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = state(directory.path());
        *state.startup_sync_result.lock().expect("startup lock") =
            Some(SyncOutcome::RetryLater {
                reason: SyncError::Auth.to_string(),
            });

        adopt_startup(&mut state);

        assert!(state.sync.auto_disabled);
        assert!(
            state
                .sync
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Auto sync is off"))
        );
    }
}
