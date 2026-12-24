use ranki_model::{StoreError, Timing};
use rune::Tx;

use crate::app::{State as AppState, ToastKind};

pub fn sync_after_session(state: &mut AppState, tx: &mut Tx) {
    if state.browse_writes_pending() {
        state.review.set_sync_owed(true);
        return;
    }
    if state.sync_auto_ready()
        && state.options.sync.enabled
        && state.options.sync.auto
    {
        end_store_session(state);
        crate::sync_now(state, tx);
    }
}

pub(super) fn begin_store_session(
    state: &mut AppState,
) -> Result<(), StoreError> {
    if state.review.session_open() {
        return Ok(());
    }
    state.store.begin_session()?;
    state.review.set_session_open(true);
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

pub fn end_store_session(state: &mut AppState) {
    state.ui_review_store_end_store_session();
}

pub(super) fn timing(state: &AppState, now: i64) -> Timing {
    state.store.timing(now).unwrap_or_else(|_| {
        Timing::v1(now, state.store.collection_created().unwrap_or(0))
    })
}

impl AppState {
    pub fn ui_review_store_end_store_session(&mut self) {
        if !self.review.session_open() {
            return;
        }
        self.review.set_session_open(false);
        self.store.end_session();
    }
}
