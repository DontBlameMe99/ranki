//! What a finished sync means: the toast, the conflict state, and the store
//! rebind a download needs.

use ranki_sync::{SyncError, SyncOutcome};
use rune::Tx;

use crate::app::{self, State as AppState, ToastKind, UiAction, View};
use crate::{browse, statistics};

use super::job::{Job, spawn_job};
use super::keyfile::reject_key;
use super::read_state;

#[expect(
    clippy::fn_params_excessive_bools,
    clippy::too_many_arguments,
    reason = "quiet and signed in describe separate sync states"
)]
pub(super) fn apply_outcome(
    state: &mut AppState,
    result: &Result<SyncOutcome, String>,
    signed_in: bool,
    quiet: bool,
    fallback_conflict: Option<String>,
    media_usn: Option<i32>,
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
    if let Ok(outcome @ (SyncOutcome::Downloaded | SyncOutcome::Merged)) =
        result
    {
        reopen_store(state, tx, outcome);
    }
    if state.sync.signed_in
        && result.as_ref().is_ok_and(SyncOutcome::is_settled)
    {
        spawn_job(state, Job::Media { media_usn }, tx);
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
            String::from("Signed in. Collection synchronized"),
        ),
        SyncOutcome::Downloaded => (
            ToastKind::Success,
            String::from("Signed in. Collection downloaded"),
        ),
        SyncOutcome::Merged => (
            ToastKind::Success,
            String::from("Signed in. Changes from both devices were merged"),
        ),
        SyncOutcome::Conflict { reason } => (
            ToastKind::Error,
            format!("Signed in. Sync needs a manual choice: {reason}"),
        ),
        SyncOutcome::Offline => (
            ToastKind::Warning,
            String::from(
                "No network connection. Sync will run when you are back online",
            ),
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
            (ToastKind::Success, String::from("Collection synchronized"))
        }
        SyncOutcome::Downloaded => {
            (ToastKind::Success, String::from("Collection downloaded"))
        }
        SyncOutcome::Merged => (
            ToastKind::Success,
            String::from("Changes from both devices were merged"),
        ),
        SyncOutcome::Conflict { reason } => (
            ToastKind::Error,
            format!("Sync needs a manual choice: {reason}"),
        ),
        SyncOutcome::Offline => (
            ToastKind::Warning,
            String::from(
                "No network connection. Sync will run when you are back online",
            ),
        ),
        SyncOutcome::RetryLater { reason } => (
            ToastKind::Error,
            format!("Sync failed: {reason}. Use Sync now to retry"),
        ),
    }
}

pub(super) fn sync_error(error: &str) -> String {
    format!("Sync failed: {error}")
}

pub(super) fn media_sync_error(error: &SyncError) -> String {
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
fn reopen_store(state: &mut AppState, tx: &mut Tx, outcome: &SyncOutcome) {
    let review_active = state.view == View::Review;
    state.store = Box::new(ranki_storage::ReopeningCollection::new(
        &state.options.paths.collection,
    ));
    state.reload_collection();
    if review_active {
        app::dispatch(state, UiAction::EndSession, tx);
        state.toast(
            ToastKind::Success,
            if matches!(outcome, SyncOutcome::Merged) {
                "Collection merged. The study session ended because its cards changed."
            } else {
                "Collection downloaded. The study session ended because its cards changed."
            },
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

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use ranki_sync::{SyncError, SyncOutcome};
    use rune::Tx;

    use crate::app::ToastKind;
    use crate::sync::fixture::window;

    use super::{apply_outcome, refresh_message, sync_message};

    #[test]
    fn an_upload_reports_the_collection_as_synchronized() {
        assert_eq!(
            sync_message(&SyncOutcome::Uploaded).1,
            "Signed in. Collection synchronized"
        );
        assert_eq!(
            refresh_message(&SyncOutcome::Uploaded).1,
            "Collection synchronized"
        );
    }

    #[test]
    fn a_merge_reports_that_both_sides_were_kept() {
        assert_eq!(
            sync_message(&SyncOutcome::Merged).1,
            "Signed in. Changes from both devices were merged"
        );
        assert_eq!(
            refresh_message(&SyncOutcome::Merged).1,
            "Changes from both devices were merged"
        );
    }

    #[test]
    fn a_merge_reopens_the_collection_the_download_landed_in() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        let mut tx = Tx::default();

        apply_outcome(
            &mut state,
            &Ok(SyncOutcome::Merged),
            false,
            false,
            None,
            None,
            &mut tx,
        );

        assert_eq!(state.sync.conflict, None);
        assert_eq!(
            state.toasts.first().map(|toast| toast.text.as_str()),
            Some("Changes from both devices were merged")
        );
    }

    #[test]
    fn auth_rejection_marks_the_result_for_the_command_line() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        state.sync.signed_in = true;
        let mut tx = Tx::default();

        apply_outcome(
            &mut state,
            &Err(SyncError::Auth.to_string()),
            true,
            true,
            None,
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
    fn an_offline_automatic_sync_stays_quiet() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        state.sync.signed_in = true;
        state.sync.error = Some(String::from("Sync failed: stale"));
        let mut tx = Tx::default();

        apply_outcome(
            &mut state,
            &Ok(SyncOutcome::Offline),
            false,
            true,
            None,
            None,
            &mut tx,
        );

        assert_eq!(state.sync.error, None);
        assert!(state.toasts.is_empty());
        assert_eq!(state.sync.conflict, None);
    }

    #[test]
    fn an_offline_request_says_why_nothing_happened() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        state.sync.signed_in = true;
        let mut tx = Tx::default();

        apply_outcome(
            &mut state,
            &Ok(SyncOutcome::Offline),
            false,
            false,
            None,
            None,
            &mut tx,
        );

        assert_eq!(state.toasts.len(), 1);
        assert_eq!(state.toasts[0].kind, ToastKind::Warning);
    }
}
