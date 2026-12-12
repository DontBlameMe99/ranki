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
        if state.sync.cancelling {
            finish_cancelled(state, &job);
        } else {
            // The replacement is installed here, on the thread that writes the
            // collection, so its check and its rename have no writer between them.
            let result = install(job, staged);
            finish(state, result, tx);
            // The run that just ended asked `AnkiWeb` before the return waiting
            // behind it, so only a run started after that return answers it.
            owed_sync(state, tx);
        }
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

/// Ends a run the user cancelled: nothing it staged is installed, and a
/// conflict it was resolving stays open for the next choice.
fn finish_cancelled(state: &mut AppState, result: &JobResult) {
    state.sync.running = None;
    state.sync.media = None;
    state.sync.cancelling = false;
    state.sync.owed = false;
    state.sync.error = None;
    if let JobResult::Outcome {
        result,
        fallback_conflict,
        ..
    } = result
    {
        // A plain sync that landed on a conflict keeps it, and so does a
        // cancelled resolution, through the fallback it carried.
        state.sync.conflict = match result {
            Ok(SyncOutcome::Conflict { reason }) => Some(reason.clone()),
            _ => fallback_conflict.clone(),
        };
    }
    // A sign-in whose login already saved its key stays signed in even
    // though its sync result is discarded.
    if let JobResult::SignIn {
        username,
        result: Ok(_),
        ..
    } = result
    {
        state.sync.signed_in = true;
        state.sync.auto_disabled = false;
        state.options.sync.enabled = true;
        state.options.sync.username = Some(username.clone());
        state.sync.password.clear();
        state.save_toast("Could not save sync setting");
    }
    state.toast(ToastKind::Warning, "Sync cancelled");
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
            state.save_toast("Could not save sync setting");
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
    use std::sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    };
    use std::thread;
    use std::time::{Duration, Instant};

    use ranki_sync::{SyncOutcome, SyncedCollection};
    use rune::Tx;

    use crate::app::State as AppState;

    use crate::sync::fixture::window;

    use crate::app::{UiAction, View, dispatch};
    use crate::sync::SyncRun;
    use crate::sync::actions::{cancel_sync, resolve_conflict};

    use super::{focus, poll};

    fn media_calls(calls: &Arc<Mutex<u32>>) -> u32 {
        *calls.lock().unwrap_or_else(PoisonError::into_inner)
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
        let idle: Arc<SyncRun> = Arc::new(move |_, _, _, _, _, _| {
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
        state.sync.media_run = Arc::new(|_, _, _, _, _, _, _, _| Ok(()));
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

    fn wait_for_cancel(cancel: &Arc<AtomicBool>) {
        while !cancel.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
    }
    /// Polls until the running job lands or two seconds pass.
    fn settle(state: &mut AppState, tx: &mut Tx) {
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(2))
            .expect("two seconds from now cannot overflow");
        while state.sync.busy() && Instant::now() < deadline {
            poll(state, state.clock, tx);
            thread::sleep(Duration::from_millis(10));
        }
        poll(state, state.clock, tx);
    }

    fn outcome_for(keep_local: bool) -> SyncOutcome {
        if keep_local {
            SyncOutcome::Uploaded
        } else {
            SyncOutcome::Downloaded
        }
    }
    fn conflicted_window(
        root: &Path,
        choices: &Arc<Mutex<Vec<bool>>>,
    ) -> AppState {
        let (mut state, _calls) = window_with_idle_runs(root);
        state.sync.signed_in = true;
        state.sync.conflict = Some(String::from("both copies changed"));
        let recorded = Arc::clone(choices);
        state.sync.conflict_run =
            Arc::new(move |_, _, _, _, _, keep_local, _| {
                recorded
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(keep_local);
                Ok(SyncedCollection {
                    outcome: outcome_for(keep_local),
                    media_usn: 0,
                    staged: None,
                })
            });
        state
    }

    #[test]
    fn keeping_either_copy_clears_the_conflict() {
        for keep_local in [false, true] {
            let directory = tempfile::tempdir().expect("temp dir");
            let choices = Arc::new(Mutex::new(Vec::new()));
            let mut state = conflicted_window(directory.path(), &choices);
            let mut tx = Tx::default();
            resolve_conflict(&mut state, keep_local, &mut tx);
            settle(&mut state, &mut tx);
            assert!(!state.sync.busy(), "keep_local={keep_local}");
            assert_eq!(state.sync.conflict, None, "keep_local={keep_local}");
            assert_eq!(state.sync.error, None, "keep_local={keep_local}");
            assert_eq!(
                choices
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_slice(),
                [keep_local],
                "the runner receives the choice the user made"
            );
        }
    }

    #[test]
    fn cancelling_a_resolution_keeps_the_conflict_open() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, _calls) = window_with_idle_runs(directory.path());
        state.sync.signed_in = true;
        state.sync.conflict = Some(String::from("both copies changed"));
        state.sync.conflict_run =
            Arc::new(|_, _, _, _, _, _, cancel: &Arc<AtomicBool>| {
                wait_for_cancel(cancel);
                Ok(SyncedCollection {
                    outcome: SyncOutcome::Downloaded,
                    media_usn: 0,
                    staged: None,
                })
            });
        let mut tx = Tx::default();
        resolve_conflict(&mut state, false, &mut tx);
        thread::sleep(Duration::from_millis(50));
        cancel_sync(&mut state);
        settle(&mut state, &mut tx);
        assert!(!state.sync.busy());
        assert!(!state.sync.cancelling);
        assert_eq!(state.sync.conflict.as_deref(), Some("both copies changed"));
        assert_eq!(state.sync.error, None);
        assert!(
            state
                .toasts
                .iter()
                .any(|toast| toast.text == "Sync cancelled")
        );
    }

    #[test]
    fn dispatch_does_nothing_while_a_conflict_waits() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, _calls) = window_with_idle_runs(directory.path());
        state.sync.signed_in = true;
        state.sync.conflict = Some(String::from("both copies changed"));
        let mut tx = Tx::default();
        dispatch(&mut state, UiAction::OpenBrowse, &mut tx);
        assert_eq!(state.view, View::Decks);
    }

    #[test]
    fn opening_the_window_syncs_the_collection() {
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, calls) = window_with_idle_runs(directory.path());
        let mut tx = Tx::default();

        focus(&mut state, true, &mut tx);

        assert_eq!(await_sync_calls(&calls), 1);
    }
}
