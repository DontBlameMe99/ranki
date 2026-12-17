use std::cell::Cell;
use std::sync::PoisonError;

use ranki_sync::{StagedCollection, SyncError, SyncOutcome};
use rune::Tx;

use crate::app::{State as AppState, ToastKind};

use super::job::{
    Job, JobResult, OutcomeMode, POLL_SECONDS, shared, spawn_job,
};
use super::keyfile::{initialize, reject_key};
use super::outcome::{
    OutcomeReport, apply_outcome, media_sync_error, sync_error,
};
use super::read_state;

const MEDIA_RETRIES: u8 = 3;

const MEDIA_RETRY_SECONDS: f64 = 30.0;

const RETURN_SYNC_SECONDS: f64 = 10.0;

thread_local! {
    static RETURNED: Cell<bool> = const { Cell::new(false) };
}

pub fn foreground() {
    RETURNED.set(true);
}

pub fn focus(state: &mut AppState, focused: bool, tx: &mut Tx) {
    if focused {
        let returned = state.clock.max(tx.clock());
        return_to_app(state, returned, tx);
    }
}

fn reached_foreground(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if !RETURNED.replace(false) {
        return false;
    }
    return_to_app(state, now, tx)
}

fn return_to_app(state: &mut AppState, returned: f64, tx: &mut Tx) -> bool {
    if state
        .sync
        .completed_at
        .is_some_and(|at| returned < at + RETURN_SYNC_SECONDS)
    {
        return false;
    }
    if state.sync.busy() || state.import_running() {
        state.sync.set_owed(true);
        return false;
    }
    start(state, tx)
}

fn owed_sync(state: &mut AppState, tx: &mut Tx) -> bool {
    if !state.sync.owed() || state.sync.busy() || state.import_running() {
        return false;
    }
    state.sync.set_owed(false);
    start(state, tx)
}

pub fn start(state: &mut AppState, tx: &mut Tx) -> bool {
    initialize(state);
    if state.sync.auto_disabled() || !auto_sync_ready(state) {
        return false;
    }
    spawn_job(
        state,
        Job::Sync {
            mode: OutcomeMode::LocalQuiet,
            fallback_conflict: None,
        },
        tx,
    );
    true
}

const fn auto_sync_ready(state: &AppState) -> bool {
    state.options.sync.enabled
        && state.options.sync.auto
        && state.sync.signed_in()
        && !state.sync.busy()
        && state.sync.conflict.is_none()
}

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

pub fn poll(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = retry_media(state, tx);
    changed |= reached_foreground(state, now, tx);
    changed |= owed_sync(state, tx);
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
        if state.sync.cancelling() {
            finish_cancelled(state, &job);
        } else {
            let result = install(job, staged);
            finish(state, result, tx);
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

fn retry_media(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(due) = state.sync.media_retry else {
        return false;
    };
    if !state.sync.signed_in() {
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

fn install(result: JobResult, staged: Option<StagedCollection>) -> JobResult {
    let Some(replacement) = staged else {
        return result;
    };
    match replacement.install() {
        Ok(()) => result,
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

fn finish_cancelled(state: &mut AppState, result: &JobResult) {
    state.sync.running = None;
    state.sync.media = None;
    state.sync.set_cancelling(false);
    state.sync.set_owed(false);
    state.sync.error = None;
    if let JobResult::Outcome {
        result,
        fallback_conflict,
        ..
    } = result
    {
        state.sync.conflict = match result {
            Ok(SyncOutcome::Conflict { reason }) => Some(reason.clone()),
            _ => fallback_conflict.clone(),
        };
    }
    if let JobResult::SignIn {
        username,
        result: Ok(_),
        ..
    } = result
    {
        state.sync.set_signed_in(true);
        state.sync.set_auto_disabled(false);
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
            state.sync.set_signed_in(true);
            state.sync.set_auto_disabled(false);
            state.options.sync.enabled = true;
            state.options.sync.username = Some(username);
            state.sync.password.clear();
            apply_outcome(
                state,
                &OutcomeReport {
                    result: &result,
                    mode: OutcomeMode::SignedIn,
                    fallback_conflict: None,
                    media_usn,
                },
                tx,
            );
            state.save_toast("Could not save sync setting");
        }
        JobResult::Outcome {
            result,
            media_usn,
            mode,
            fallback_conflict,
        } => apply_outcome(
            state,
            &OutcomeReport {
                result: &result,
                mode,
                fallback_conflict,
                media_usn,
            },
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

fn retry_or_report_media(state: &mut AppState, error: &SyncError, tx: &mut Tx) {
    if *error == SyncError::Offline {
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

    fn window_with_idle_runs(root: &Path) -> (AppState, Arc<Mutex<u32>>) {
        let mut state = window(root);
        ranki_sync::set_host_key(
            &state.options.paths.sync_state,
            "stored-hkey",
        )
        .expect("stored key");
        let calls = Arc::new(Mutex::new(0_u32));
        let counter = Arc::clone(&calls);
        let idle: Arc<SyncRun> = Arc::new(move |_| {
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
        state.sync.media_run = Arc::new(|_, _, _| Ok(()));
        (state, calls)
    }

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
        state.sync.set_signed_in(true);
        state.sync.conflict = Some(String::from("both copies changed"));
        let recorded = Arc::clone(choices);
        state.sync.conflict_run = Arc::new(move |_, keep_local| {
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
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, _calls) = window_with_idle_runs(directory.path());
        state.sync.set_signed_in(true);
        state.sync.conflict = Some(String::from("both copies changed"));
        state.sync.conflict_run = Arc::new(|context, _| {
            wait_for_cancel(context.cancel);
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
        assert!(!state.sync.cancelling());
        assert_eq!(state.sync.conflict.as_deref(), Some("both copies changed"));
        assert_eq!(state.sync.error, None);
        assert!(
            state
                .toasts
                .entries()
                .iter()
                .any(|toast| toast.options.text == "Sync cancelled")
        );
        let directory = tempfile::tempdir().expect("temp dir");
        let (mut state, _calls) = window_with_idle_runs(directory.path());
        state.sync.set_signed_in(true);
        state.sync.conflict = Some(String::from("both copies changed"));
        let mut tx = Tx::default();
        dispatch(&mut state, &UiAction::OpenBrowse, &mut tx);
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
