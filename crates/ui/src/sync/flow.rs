//! The window's sync lifecycle: the startup sync, the progress poll, and the
//! frame that ends a run.

use std::cell::Cell;
use std::sync::PoisonError;

use ranki_sync::{StagedCollection, SyncError, SyncOutcome};
use rune::Tx;

use crate::app::{State as AppState, ToastKind};

use super::job::{Job, JobResult, POLL_SECONDS, shared, spawn_job};
use super::keyfile::{initialize, reject_key};
use super::outcome::{apply_outcome, media_sync_error, sync_error};
use super::{read_state, should_auto_sync};

/// Media retries after a failed refresh before it is reported.
///
/// A refresh resumes from its checkpoint, so a retry costs one manifest
/// request rather than the whole library.
const MEDIA_RETRIES: u8 = 3;

/// Delay before the next media attempt.
///
/// Frames stop while the window is in the background, so a retry that falls due
/// meanwhile runs once the window is back.
const MEDIA_RETRY_SECONDS: f64 = 30.0;

/// Shortest gap between two syncs a return to the app starts.
///
/// A return within this of the last sync finds what that sync brought, so it
/// is not worth a second request to `AnkiWeb`.
const RETURN_SYNC_SECONDS: f64 = 10.0;

thread_local! {
    /// Set when a host says the window came back to the front, and taken by
    /// the frame that follows.
    ///
    /// A host reports this on the frame's own thread, right before the frame
    /// that resumes.
    static RETURNED: Cell<bool> = const { Cell::new(false) };
}

/// Records that the window came back to the foreground.
///
/// A phone has no window focus to report, so its activity says so itself
/// before it hands the resume to Rune. The frame that follows syncs.
pub fn foreground() {
    RETURNED.set(true);
}

/// Syncs when the window comes to the front.
///
/// The desktop reports this on every focus change, and it is the window
/// coming back from another app.
pub fn focus(state: &mut AppState, focused: bool, tx: &mut Tx) {
    if focused {
        // The frame's own time. The window's clock is the last poll's, which a
        // window that stopped drawing left a frame or more behind.
        let returned = state.clock.max(tx.clock());
        return_to_app(state, returned, tx);
    }
}

/// Starts the sync a host's return owes, on the frame that follows it. Says
/// whether that return started a run.
fn reached_foreground(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if !RETURNED.replace(false) {
        return false;
    }
    return_to_app(state, now, tx)
}

/// Starts the sync a return to the app runs at `returned`, unless the last one
/// is too recent for another, so switching away and straight back does not ask
/// `AnkiWeb` each time. Says whether it started a run.
fn return_to_app(state: &mut AppState, returned: f64, tx: &mut Tx) -> bool {
    if state
        .sync
        .completed_at
        .is_some_and(|at| returned < at + RETURN_SYNC_SECONDS)
    {
        return false;
    }
    // A run in flight already asks `AnkiWeb` what changed, and an import is
    // writing the collection, so the return syncs once either ends.
    if state.sync.busy() || state.import_running {
        state.sync.owed = true;
        return false;
    }
    start(state, tx)
}

/// Runs the sync a return to the app owed while a run or an import held the
/// collection.
fn owed_sync(state: &mut AppState, tx: &mut Tx) -> bool {
    if !state.sync.owed || state.sync.busy() || state.import_running {
        return false;
    }
    state.sync.owed = false;
    start(state, tx)
}

/// Starts the automatic sync the window performs when it opens, and the one a
/// return to the app runs again. Says whether it started a run.
pub fn start(state: &mut AppState, tx: &mut Tx) -> bool {
    initialize(state);
    if state.sync.auto_disabled
        || !should_auto_sync(
            state.options.sync.enabled,
            state.options.sync.auto,
            state.sync.signed_in,
            state.sync.busy(),
            state.sync.conflict.is_some(),
        )
    {
        return false;
    }
    spawn_job(
        state,
        Job::Sync {
            signed_in: false,
            quiet: true,
            fallback_conflict: None,
        },
        tx,
    );
    true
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
        SyncOutcome::Offline
        | SyncOutcome::NoChanges
        | SyncOutcome::Uploaded
        | SyncOutcome::Downloaded
        | SyncOutcome::Merged => {}
    }
}

/// Reports background progress and wakes the frame that ends it.
pub fn poll(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = retry_media(state, tx);
    changed |= reached_foreground(state, now, tx);
    changed |= owed_sync(state, tx);
    // A bulk write runs the collection on its own thread, so a replacement a
    // run finished with waits until that queue is idle: the check and the
    // rename below then have no writer between them.
    let writes_idle = state.browse.queue.pending() == 0;
    let (activity, media, result, staged, parked) = {
        let mut guard = shared(&state.sync.shared);
        let parked = !writes_idle && guard.staged.is_some();
        let result = if parked { None } else { guard.result.take() };
        let staged = if result.is_some() {
            guard.staged.take()
        } else {
            None
        };
        (guard.activity, guard.media, result, staged, parked)
    };
    // A parked replacement keeps the run's claim on the window, so no other run
    // starts on top of it and the panel keeps showing it.
    if activity != state.sync.running && !parked {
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
        // The replacement is installed here, on the thread that writes the
        // collection, so its check and its rename have no writer between them.
        let result = install(job, staged);
        finish(state, result, tx);
        // The run that just ended asked `AnkiWeb` before the return waiting
        // behind it, so only a run started after that return answers it.
        owed_sync(state, tx);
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

/// Runs the media retry that fell due while the window was idle or in the
/// background.
fn retry_media(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(due) = state.sync.media_retry else {
        return false;
    };
    if !state.sync.signed_in {
        clear_media_retry(state);
        return false;
    }
    if state.clock < due || state.sync.busy() {
        return false;
    }
    state.sync.media_retry = None;
    spawn_job(state, Job::Media { media_usn: None }, tx);
    true
}

/// Installs the replacement the run staged, and reports a refusal in place of
/// the run's own result.
fn install(result: JobResult, staged: Option<StagedCollection>) -> JobResult {
    let Some(replacement) = staged else {
        return result;
    };
    match replacement.install() {
        Ok(()) => result,
        // A write landed while the sync ran. Nothing was replaced, and the next
        // sync reads both copies again, so this is news rather than a failure
        // to report as one.
        Err(SyncError::Conflict(_)) => JobResult::Failure {
            error: String::from(
                "The collection changed while the sync finished, so the \
                 downloaded collection was not installed. The next sync takes \
                 it.",
            ),
        },
        Err(error) => JobResult::Failure {
            error: format!("Sync could not replace the collection: {error}"),
        },
    }
}

fn finish(state: &mut AppState, result: JobResult, tx: &mut Tx) {
    state.sync.running = None;
    state.sync.media = None;
    match result {
        JobResult::SignIn {
            username,
            result,
            media_usn,
        } => {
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
            apply_outcome(state, &result, true, false, None, media_usn, tx);
            if let Err(error) = state.save_now() {
                state.toast(
                    ToastKind::Error,
                    format!("Could not save sync setting: {error}"),
                );
            }
        }
        JobResult::Outcome {
            result,
            media_usn,
            signed_in,
            quiet,
            fallback_conflict,
        } => apply_outcome(
            state,
            &result,
            signed_in,
            quiet,
            fallback_conflict,
            media_usn,
            tx,
        ),
        JobResult::Media { result } => match result {
            Ok(()) => clear_media_retry(state),
            Err(error) => retry_or_report_media(state, &error, tx),
        },
        JobResult::Failure { error } => {
            state.sync.error = Some(error.clone());
            state.toast(ToastKind::Error, error);
        }
    }
}

/// Queues another media attempt, or reports the failure once the attempts are
/// spent.
///
/// Mobile loses network access while the window is in the background. The
/// refresh resumes from its checkpoint, so retrying is cheap and the failure
/// only needs reporting when it keeps failing in the foreground.
fn retry_or_report_media(state: &mut AppState, error: &SyncError, tx: &mut Tx) {
    if *error == SyncError::Offline {
        // The checkpoint resumes the refresh after the next collection sync,
        // which cannot happen before the network is back.
        clear_media_retry(state);
        return;
    }
    if error.is_retryable() && state.sync.media_attempts < MEDIA_RETRIES {
        state.sync.media_attempts = state.sync.media_attempts.saturating_add(1);
        let due = state.clock + MEDIA_RETRY_SECONDS;
        state.sync.media_retry = Some(due);
        tx.wake_at(due);
        return;
    }
    clear_media_retry(state);
    let message = media_sync_error(error);
    state.sync.error = Some(message.clone());
    if *error == SyncError::Auth {
        reject_key(state);
    }
    state.toast(ToastKind::Error, message);
}

const fn clear_media_retry(state: &mut AppState) {
    state.sync.media_retry = None;
    state.sync.media_attempts = 0;
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::{Arc, Mutex, PoisonError, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use ranki_model::NewNote;
    use ranki_model::Store;
    use ranki_sync::{
        MockResponse, MockTransport, SyncClient, SyncError, SyncMethod,
        SyncOutcome, SyncState, SyncedCollection,
    };
    use rune::Tx;
    use serde_json::json;

    use crate::app::State as AppState;
    use crate::browse::{Outcome, poll_writes};
    use crate::sync::fixture::window;
    use crate::sync::job::{Job, JobResult, shared, spawn_job};
    use crate::sync::{MediaRun, SyncActivity, SyncRun};

    use super::{
        MEDIA_RETRIES, MEDIA_RETRY_SECONDS, RETURN_SYNC_SECONDS, adopt_startup,
        focus, foreground, poll, return_to_app,
    };
    use crate::sync::now_secs;

    /// A window whose media runner counts calls instead of reaching the
    /// network.
    fn window_with_idle_media(root: &Path) -> (AppState, Arc<Mutex<u32>>) {
        let mut state = window(root);
        let calls = Arc::new(Mutex::new(0_u32));
        let counter = Arc::clone(&calls);
        let idle: Arc<MediaRun> = Arc::new(move |_, _, _, _, _, _, _| {
            let mut guard =
                counter.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = guard.saturating_add(1);
            Ok(())
        });
        state.sync.media_run = idle;
        state.sync.signed_in = true;
        (state, calls)
    }

    fn media_calls(calls: &Arc<Mutex<u32>>) -> u32 {
        *calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits up to two seconds for the spawned job to reach the runner.
    fn await_media_calls(calls: &Arc<Mutex<u32>>) -> u32 {
        let timeout = Duration::from_secs(2);
        let started = Instant::now();
        while started.elapsed() < timeout && media_calls(calls) == 0 {
            thread::sleep(Duration::from_millis(10));
        }
        media_calls(calls)
    }

    /// A window signed in with a stored key, whose collection and media
    /// runners count calls instead of reaching the network.
    fn window_with_idle_runs(root: &Path) -> (AppState, Arc<Mutex<u32>>) {
        let mut state = window(root);
        ranki_sync::set_host_key(
            &state.options.paths.sync_state,
            "stored-hkey",
        )
        .expect("stored key");
        let calls = Arc::new(Mutex::new(0_u32));
        let counter = Arc::clone(&calls);
        let idle: Arc<SyncRun> = Arc::new(move |_, _, _, _, _| {
            let mut guard =
                counter.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = guard.saturating_add(1);
            Ok(SyncedCollection {
                outcome: SyncOutcome::NoChanges,
                media_usn: 0,
                staged: None,
            })
        });
        state.sync.sync_run = idle;
        state.sync.media_run = Arc::new(|_, _, _, _, _, _, _| Ok(()));
        (state, calls)
    }

    /// Waits up to two seconds for the spawned sync to reach its runner.
    fn await_sync_calls(calls: &Arc<Mutex<u32>>) -> u32 {
        let timeout = Duration::from_secs(2);
        let started = Instant::now();
        while started.elapsed() < timeout && media_calls(calls) == 0 {
            thread::sleep(Duration::from_millis(10));
        }
        media_calls(calls)
    }

    #[test]
    fn opening_the_window_syncs_the_collection() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();

        focus(&mut state, true, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }

    /// A phone reports its own returns, because its host has no window focus
    /// to report. The frame after the report starts the sync.
    #[test]
    fn a_reported_return_syncs_on_the_frame_that_follows() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();
        state.started = true;
        state.clock = 60.0;

        foreground();
        frame(&mut state, 200.0, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }

    /// One resume is one sync, however many frames it takes to show.
    #[test]
    fn a_reported_return_is_taken_once() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();
        state.started = true;

        foreground();
        frame(&mut state, 200.0, &mut tx);
        frame(&mut state, 201.0, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }

    #[test]
    fn losing_focus_does_not_sync() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();

        focus(&mut state, false, &mut tx);

        assert_eq!(media_calls(&calls), 0);
        assert!(state.sync.running.is_none());
    }

    #[test]
    fn a_quick_return_inside_the_cooldown_does_not_sync() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();
        state.clock = 100.0;
        state.sync.completed_at = Some(100.0 - RETURN_SYNC_SECONDS / 2.0);

        focus(&mut state, true, &mut tx);

        assert_eq!(media_calls(&calls), 0);
        assert!(state.sync.running.is_none());
    }

    /// A focus return lands at the frame's own time, so it starts a sync that
    /// the window's clock, still on the frame before, would have read as too
    /// recent.
    #[test]
    fn a_return_ten_seconds_after_a_sync_starts_one() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();
        state.clock = 109.0;
        state.sync.completed_at = Some(100.0);

        return_to_app(&mut state, 110.5, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }

    /// A run in flight asked `AnkiWeb` before the return, so the return waits
    /// for it to end and then syncs.
    #[test]
    fn a_return_during_a_run_syncs_when_it_ends() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        state.started = true;
        let mut tx = Tx::default();
        state.sync.running = Some(SyncActivity::Syncing);
        shared(&state.sync.shared).activity = Some(SyncActivity::Syncing);

        foreground();
        frame(&mut state, 200.0, &mut tx);

        assert_eq!(media_calls(&calls), 0);
        assert!(state.sync.owed);

        shared(&state.sync.shared).result =
            Some(JobResult::Media { result: Ok(()) });
        frame(&mut state, 201.0, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
        assert!(!state.sync.owed);
    }

    /// A run can finish while the window draws nothing, so the return finds it
    /// still marked as running. It ended before the return, so the return
    /// needs its own sync.
    #[test]
    fn a_return_after_a_run_finished_away_syncs() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        state.started = true;
        let mut tx = Tx::default();
        state.sync.running = Some(SyncActivity::Syncing);
        shared(&state.sync.shared).result = Some(JobResult::Outcome {
            result: Err(String::from("offline")),
            media_usn: None,
            signed_in: false,
            quiet: true,
            fallback_conflict: None,
        });

        foreground();
        frame(&mut state, 200.0, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
        assert!(!state.sync.owed);
    }

    /// An import writes the collection, so a return waits for it rather than
    /// reading it half written.
    #[test]
    fn a_return_during_an_import_syncs_when_it_ends() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        state.started = true;
        state.import_running = true;
        let mut tx = Tx::default();

        foreground();
        frame(&mut state, 200.0, &mut tx);

        assert_eq!(media_calls(&calls), 0);
        assert!(state.sync.owed);

        state.import_running = false;
        frame(&mut state, 201.0, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }

    #[test]
    fn a_window_that_is_not_signed_in_does_not_sync_on_a_return() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        state.started = true;
        let mut tx = Tx::default();

        focus(&mut state, true, &mut tx);

        assert!(!state.sync.signed_in);
        assert!(state.sync.running.is_none());
    }

    fn failed_media(state: &AppState, error: SyncError) {
        shared(&state.sync.shared).result =
            Some(JobResult::Media { result: Err(error) });
    }

    /// One frame of the sync subsystem, as `app::poll` runs it after setting
    /// the clock.
    fn frame(state: &mut AppState, now: f64, tx: &mut Tx) {
        state.clock = now;
        poll(state, now, tx);
    }

    #[test]
    fn adopted_auth_failure_disables_auto_sync() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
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

    #[test]
    fn a_failed_media_refresh_is_retried_when_the_window_runs_again() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_media(directory.path());
        let mut tx = Tx::default();
        failed_media(
            &state,
            SyncError::Network(
                "failed to lookup address information: no address associated \
                 with hostname"
                    .to_owned(),
            ),
        );

        frame(&mut state, 100.0, &mut tx);

        assert!(state.sync.error.is_none());
        assert!(state.toasts.is_empty());
        assert_eq!(state.sync.media_attempts, 1);
        let due = state.sync.media_retry.expect("retry scheduled");
        assert!(due == 100.0 + MEDIA_RETRY_SECONDS, "{due}");

        frame(&mut state, due, &mut tx);

        assert!(state.sync.media_retry.is_none());
        assert_eq!(await_media_calls(&calls), 1);
    }

    #[test]
    fn the_last_media_attempt_reports_the_failure() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_media(directory.path());
        state.sync.media_attempts = MEDIA_RETRIES;
        let mut tx = Tx::default();
        failed_media(&state, SyncError::Timeout);

        frame(&mut state, 100.0, &mut tx);

        assert!(state.sync.media_retry.is_none());
        assert_eq!(state.sync.media_attempts, 0);
        assert!(
            state
                .sync
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("Media sync failed"))
        );
        assert_eq!(state.toasts.len(), 1);
        assert_eq!(media_calls(&calls), 0);
    }

    #[test]
    fn a_rejected_key_reports_the_media_error_at_once() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_media(directory.path());
        let mut tx = Tx::default();
        failed_media(&state, SyncError::Auth);

        frame(&mut state, 100.0, &mut tx);

        assert!(state.sync.media_retry.is_none());
        assert!(state.sync.auto_disabled);
        assert_eq!(state.toasts.len(), 1);
        assert_eq!(media_calls(&calls), 0);
    }

    /// Creates a collection that took one write, and reports its stamp.
    fn written_collection(path: &Path) -> i64 {
        let mut collection =
            ranki_storage::Collection::create(path).expect("remote collection");
        collection
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![String::from("phone"), String::from("back")],
                tags: Vec::new(),
            })
            .expect("add note");
        let modified = collection.collection_modified().expect("stamp");
        collection.checkpoint().expect("checkpoint");
        collection.close().expect("close");
        modified
    }

    /// Writes the sync state a window starts from, in step with its copy.
    fn write_sync_state(path: &Path, local_mod: i64) {
        let state = SyncState {
            host_key: String::from("stored-hkey"),
            last_mod: Some(local_mod),
            last_local_mod: Some(local_mod),
            ..SyncState::default()
        };
        fs::write(path, serde_json::to_vec(&state).expect("state json"))
            .expect("state file");
    }

    /// Runs one staged download of the remote copy against these paths.
    #[expect(
        clippy::too_many_arguments,
        reason = "the stub mirrors the paths and retry inputs the runner takes"
    )]
    fn staged_download(
        collection: &Path,
        media_dir: &Path,
        state_path: &Path,
        remote: &Path,
        remote_mod: i64,
    ) -> Result<SyncedCollection, String> {
        let transport = MockTransport::new()
            .with_response(
                SyncMethod::Meta,
                MockResponse::ok_json(&json!({
                    "mod": remote_mod,
                    "scm": 0,
                    "usn": 7,
                    "ts": now_secs(),
                    "empty": false,
                    "cont": true,
                    "media_usn": 0,
                }))
                .expect("meta"),
            )
            .with_response(
                SyncMethod::Download,
                MockResponse::ok_bytes(fs::read(remote).expect("remote bytes"))
                    .expect("download"),
            );
        let mut client =
            SyncClient::new(transport, collection, media_dir, state_path)
                .map_err(|error| error.to_string())?;
        client.stage_install();
        client
            .sync_with_media_usn(None)
            .map_err(|error| error.to_string())
    }

    /// Whether the store reports `stamp`.
    fn reports(state: &AppState, stamp: i64) -> bool {
        state.store.collection_modified().ok() == Some(stamp)
    }

    /// Runs frames until the store reports `stamp`, for up to two seconds.
    fn await_install(state: &mut AppState, tx: &mut Tx, stamp: i64) -> bool {
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(2))
            .expect("deadline");
        frame(state, 200.0, tx);
        while !reports(state, stamp) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            frame(state, 200.0, tx);
        }
        reports(state, stamp)
    }

    /// The worker stages a download and the frame installs it, so the
    /// collection, the store and the stamps are replaced on the thread that
    /// writes them.
    #[test]
    fn the_frame_installs_the_replacement_the_worker_staged() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        let paths = state.options.paths.clone();
        let local_mod = state.store.collection_modified().expect("local stamp");
        let remote = directory.path().join("remote.anki2");
        let remote_mod = written_collection(&remote);
        write_sync_state(&paths.sync_state, local_mod);
        state.sync.sync_run =
            Arc::new(move |collection, media_dir, paths, _, _| {
                staged_download(
                    collection, media_dir, paths, &remote, remote_mod,
                )
            });
        let mut tx = Tx::default();

        spawn_job(
            &mut state,
            Job::Sync {
                signed_in: false,
                quiet: true,
                fallback_conflict: None,
            },
            &mut tx,
        );

        assert!(await_install(&mut state, &mut tx, remote_mod));
        assert!(state.sync.error.is_none(), "{:?}", state.sync.error);
        // A store left on the replaced file would still report the old stamp.
        assert_eq!(
            state.store.collection_modified().expect("installed stamp"),
            remote_mod
        );
        assert_eq!(
            SyncState::load(&paths.sync_state)
                .expect("state file")
                .last_mod,
            Some(remote_mod)
        );
    }

    /// A bulk write runs the collection on its own thread, so the replacement
    /// waits for that queue to drain instead of renaming under it.
    #[test]
    fn a_bulk_write_holds_the_replacement_until_it_finishes() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        let paths = state.options.paths.clone();
        let local_mod = state.store.collection_modified().expect("local stamp");
        let remote = directory.path().join("remote.anki2");
        let remote_mod = written_collection(&remote);
        write_sync_state(&paths.sync_state, local_mod);
        let synced = staged_download(
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &remote,
            remote_mod,
        )
        .expect("staged download");
        assert_eq!(synced.outcome, SyncOutcome::Downloaded);
        // A write the queue still owes, held open until this test says so.
        let (release, held) = mpsc::channel::<()>();
        let job = Box::new(move |_: &mut dyn Store| {
            let _ = held.recv();
            Outcome::default()
        });
        let _ = state.browse.queue.submit(&mut *state.store, job);
        assert_eq!(state.browse.queue.pending(), 1);
        // What `spawn_job` shows while the run it started is in flight.
        state.sync.running = Some(SyncActivity::Syncing);
        {
            let mut guard = shared(&state.sync.shared);
            guard.result = Some(JobResult::Outcome {
                result: Ok(synced.outcome.clone()),
                media_usn: Some(synced.media_usn),
                signed_in: false,
                quiet: true,
                fallback_conflict: None,
            });
            guard.staged = synced.staged;
        }
        let mut tx = Tx::default();

        frame(&mut state, 200.0, &mut tx);

        // The write is still running, so the collection kept its own copy and
        // the run still holds the window.
        assert_eq!(
            state.store.collection_modified().expect("local stamp"),
            local_mod
        );
        assert!(state.sync.busy(), "the run keeps its claim while it waits");
        // A run started on top of the parked replacement would drop it.
        spawn_job(
            &mut state,
            Job::Sync {
                signed_in: false,
                quiet: true,
                fallback_conflict: None,
            },
            &mut tx,
        );
        assert!(shared(&state.sync.shared).result.is_some());
        release.send(()).expect("release");
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(2))
            .expect("deadline");
        while state.browse.queue.pending() > 0 {
            assert!(Instant::now() < deadline, "the write never finished");
            poll_writes(&mut state, 200.0, &mut tx);
            thread::sleep(Duration::from_millis(5));
        }

        frame(&mut state, 200.0, &mut tx);

        assert_eq!(
            state.store.collection_modified().expect("installed stamp"),
            remote_mod
        );
    }

    /// A bulk write that moves the collection while a download is staged keeps
    /// its row: nothing is replaced, and the window says so.
    #[test]
    fn a_bulk_write_during_a_download_keeps_its_row() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        let paths = state.options.paths.clone();
        let local_mod = state.store.collection_modified().expect("local stamp");
        let remote = directory.path().join("remote.anki2");
        let remote_mod = written_collection(&remote);
        write_sync_state(&paths.sync_state, local_mod);
        let synced = staged_download(
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &remote,
            remote_mod,
        )
        .expect("staged download");
        // A write that lands after the sync read the collection, the way a bulk
        // edit does.
        let card = {
            let mut store = ranki_storage::Collection::open(&paths.collection)
                .expect("open");
            let cards = store
                .add_note(&NewNote {
                    model_id: 1,
                    deck_id: 1,
                    fields: vec![String::from("here"), String::from("back")],
                    tags: Vec::new(),
                })
                .expect("add note");
            let card = cards.first().copied().expect("card id");
            store.checkpoint().expect("checkpoint");
            store.close().expect("close");
            card
        };
        state.sync.running = Some(SyncActivity::Syncing);
        {
            let mut guard = shared(&state.sync.shared);
            guard.result = Some(JobResult::Outcome {
                result: Ok(synced.outcome.clone()),
                media_usn: Some(synced.media_usn),
                signed_in: false,
                quiet: true,
                fallback_conflict: None,
            });
            guard.staged = synced.staged;
        }
        let mut tx = Tx::default();

        frame(&mut state, 200.0, &mut tx);

        assert!(state.store.card(card).expect("card").is_some());
        // A stamp is a millisecond time, and this clock can tie or step back,
        // so compare against the collection's own stamp before the write
        // rather than the remote copy's.
        assert_ne!(
            state.store.collection_modified().expect("written stamp"),
            local_mod,
            "the write moved the collection's stamp"
        );
        let error = state.sync.error.as_deref().unwrap_or_default();
        assert!(error.contains("not installed"), "{error}");
        assert_eq!(
            SyncState::load(&paths.sync_state)
                .expect("state file")
                .last_mod,
            Some(local_mod)
        );
    }

    #[test]
    fn an_offline_media_refresh_waits_for_the_network_quietly() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_media(directory.path());
        let mut tx = Tx::default();
        failed_media(&state, SyncError::Offline);

        frame(&mut state, 100.0, &mut tx);

        assert!(state.sync.media_retry.is_none());
        assert_eq!(state.sync.media_attempts, 0);
        assert!(state.toasts.is_empty());
        assert!(!state.sync.auto_disabled);
        assert_eq!(media_calls(&calls), 0);
    }
}
