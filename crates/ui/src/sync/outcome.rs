//! What a finished sync means: the toast, the conflict state, and the store
//! rebind a download needs.

use ranki_sync::{SyncError, SyncOutcome};
use rune::Tx;

use crate::app::{self, State as AppState, ToastKind, UiAction, View};
use crate::{
    add_card, browse, deck_options, exam, filtered_deck, note_types,
    statistics, study_ahead, tags,
};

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
    // A conflict opens its own modal, so it needs no toast under it.
    let conflict_modal = matches!(result, Ok(SyncOutcome::Conflict { .. }));
    if (!quiet || needs_attention) && !conflict_modal {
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
    // Dialogs holding collection values would save the old copy back into
    // the downloaded one, so they close with the replaced collection.
    deck_options::close(state);
    filtered_deck::close(state);
    exam::close(state);
    study_ahead::close(state);
    state.confirmation = None;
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
    if state.view == View::AddCard && state.add.editing_note().is_some() {
        // The form shows a note from the collection that was just replaced,
        // so it clears instead of saving the old copy back over the new one.
        // A new card keeps its unsaved text: it names nothing in either copy.
        add_card::reset_draft(state);
        state.toast(
            ToastKind::Success,
            "Collection downloaded. The card you were editing was cleared because its collection changed.",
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
    if state.view == View::NoteTypes {
        note_types::refresh(state);
    }
    if state.view == View::Tags {
        tags::refresh(state);
    }
}
