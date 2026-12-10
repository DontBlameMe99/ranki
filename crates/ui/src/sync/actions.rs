//! Sync commands from the panel: sign in and out, sync now, and the conflict
//! choice.

use ranki_sync::clear_host_key;
use rune::Tx;

use crate::app::{State as AppState, ToastKind, UiAction};

use super::job::{Job, spawn_job};
use super::keyfile::initialize;
use crate::app::now_secs;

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
    if !state.sync.signed_in || state.sync.auto_disabled {
        return;
    }
    let previous = state.options.sync.auto;
    state.options.sync.auto = !previous;
    if let Err(error) = state.save_now() {
        state.options.sync.auto = previous;
        state.toast(
            ToastKind::Error,
            format!("Could not save sync setting: {error}"),
        );
    }
}

pub(super) fn sign_out(state: &mut AppState) {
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
    if let Err(error) = state.save_now() {
        state.toast(
            ToastKind::Error,
            format!("Signed out, but could not save settings: {error}"),
        );
    } else {
        state.toast(ToastKind::Success, "Signed out of AnkiWeb");
    }
}

pub(super) fn sign_in(state: &mut AppState, tx: &mut Tx) {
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
pub(super) fn start_sync(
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

pub(super) fn resolve_conflict(
    state: &mut AppState,
    keep_local: bool,
    tx: &mut Tx,
) {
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

/// Seeds the settings scene with a signed-in sync card.
pub fn seed_signed_in_for_scene(state: &mut AppState) {
    state.sync.initialized = true;
    state.sync.signed_in = true;
    state.sync.auto_disabled = false;
    state.sync.conflict = None;
    state.sync.error = None;
    state.sync.last_success = Some(now_secs().saturating_sub(300));
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::toggle_auto_sync;
    use crate::sync::SyncActivity;
    use crate::sync::fixture::window;

    #[test]
    fn auto_sync_switches_while_a_sync_runs() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut state = window(directory.path());
        state.sync.signed_in = true;
        state.sync.running = Some(SyncActivity::Syncing);
        let before = state.options.sync.auto;

        toggle_auto_sync(&mut state);

        assert_ne!(state.options.sync.auto, before);
    }
}
