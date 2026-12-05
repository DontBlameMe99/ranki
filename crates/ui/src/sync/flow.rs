//! The window's sync lifecycle: the startup sync, the progress poll, and the
//! frame that ends a run.

use std::sync::PoisonError;

use ranki_sync::{SyncError, SyncOutcome};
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

/// How long the window must have drawn nothing before its return counts as
/// coming back to the app. Switching to another app for a moment is not worth
/// a request to `AnkiWeb`.
const AWAY_SECONDS: f64 = 5.0;

/// Shortest gap between two syncs a return to the app starts.
const RETURN_SYNC_SECONDS: f64 = 10.0;

/// Syncs when the window comes to the front.
///
/// A phone reports this when the app opens. Desktop reports it on every focus
/// change, and it is the window coming back from another app.
pub fn focus(state: &mut AppState, focused: bool, tx: &mut Tx) {
    if focused {
        // The frame's own time. The window's clock is the last poll's, which a
        // window that stopped drawing left a frame or more behind.
        let returned = state.clock.max(tx.clock());
        return_to_app(state, returned, tx);
    }
}

/// Syncs when the window returns after it drew nothing for [`AWAY_SECONDS`].
///
/// Frames stop while the window is hidden, minimised, or in the background on
/// a phone, so the clock jumps by the time it spent away. A phone reports a
/// return from the background this way alone, with no focus change.
pub fn resume(state: &mut AppState, away: f64, tx: &mut Tx) {
    if state.started && away >= AWAY_SECONDS {
        return_to_app(state, state.clock + away, tx);
    }
}

/// Starts the sync a return to the app runs at `returned`, unless the last one
/// is too recent for another, so switching away and straight back does not ask
/// `AnkiWeb` each time.
fn return_to_app(state: &mut AppState, returned: f64, tx: &mut Tx) {
    if state
        .sync
        .completed_at
        .is_some_and(|at| returned < at + RETURN_SYNC_SECONDS)
    {
        return;
    }
    start(state, tx);
}

/// Starts the automatic sync the window performs when it opens, and the one a
/// return to the app runs again.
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
        SyncOutcome::Offline
        | SyncOutcome::NoChanges
        | SyncOutcome::Uploaded
        | SyncOutcome::Downloaded => {}
    }
}

/// Reports background progress and wakes the frame that ends it.
pub fn poll(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = retry_media(state, tx);
    let (activity, media, result) = {
        let mut guard = shared(&state.sync.shared);
        (guard.activity, guard.media, guard.result.take())
    };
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
    use std::path::Path;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    use ranki_sync::{SyncError, SyncOutcome, SyncedCollection};
    use rune::Tx;

    use crate::app::{State as AppState, poll as app_poll};
    use crate::sync::fixture::window;
    use crate::sync::job::{JobResult, shared};
    use crate::sync::{MediaRun, SyncRun};

    use super::{
        MEDIA_RETRIES, MEDIA_RETRY_SECONDS, RETURN_SYNC_SECONDS, adopt_startup,
        focus, poll, resume, return_to_app,
    };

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

    #[test]
    fn a_window_that_comes_back_after_a_while_syncs() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();
        state.started = true;

        resume(&mut state, 60.0, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }

    #[test]
    fn a_moment_away_is_not_a_return() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();
        state.started = true;

        resume(&mut state, 1.0, &mut tx);

        assert_eq!(media_calls(&calls), 0);
        assert!(state.sync.running.is_none());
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

    /// The cooldown counts from the return, not from the last frame the window
    /// drew, which `app::poll` leaves behind by the time it asks.
    #[test]
    fn a_return_after_a_long_trip_syncs_right_after_a_sync() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        state.started = true;
        state.clock = 101.0;
        state.sync.completed_at = Some(100.0);
        let mut tx = Tx::default();

        app_poll(&mut state, 200.0, &mut tx);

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
