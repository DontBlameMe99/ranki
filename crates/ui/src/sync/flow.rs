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

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use ranki_sync::{SyncError, SyncOutcome};

    use crate::sync::fixture::window;

    use super::adopt_startup;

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
}
