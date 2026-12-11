//! Store session lifetime and the collection writes a study session makes.

use ranki_model::{StoreError, Timing};
use rune::Tx;

use crate::{
    app::{State as AppState, ToastKind, UiAction},
    sync,
};

pub fn sync_after_session(state: &mut AppState, tx: &mut Tx) {
    // A sync reads the collection stamp first, so one started while the
    // final grade is still owed would report no changes and miss it. The
    // poll runs it once the queue drains.
    if state.browse.queue.pending() > 0 {
        state.review.sync_owed = true;
        return;
    }
    if !state.sync.auto_disabled
        && state.options.sync.enabled
        && state.options.sync.auto
        && state.sync.signed_in
    {
        end_store_session(state);
        sync::handle(state, UiAction::SyncNow, tx);
    }
}

pub(super) fn begin_store_session(
    state: &mut AppState,
) -> Result<(), StoreError> {
    if state.review.session_open {
        return Ok(());
    }
    state.store.begin_session()?;
    state.review.session_open = true;
    Ok(())
}

pub(super) fn reopen_store_session(state: &mut AppState) -> bool {
    match begin_store_session(state) {
        Ok(()) => true,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not reopen study session: {error}"),
            );
            false
        }
    }
}

/// Releases the store session once, when one is open.
pub fn end_store_session(state: &mut AppState) {
    if !state.review.session_open {
        return;
    }
    state.review.session_open = false;
    state.store.end_session();
}

pub(super) fn timing(state: &AppState, now: i64) -> Timing {
    state.store.timing(now).unwrap_or_else(|_| {
        Timing::v1(now, state.store.collection_created().unwrap_or(0))
    })
}
