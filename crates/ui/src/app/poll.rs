//! Timers: startup work, screen ticks, the collection stamp, and toasts.

use std::sync::PoisonError;

use rune::Tx;

use super::collection::current_stamp;
use super::{State, View, poll_startup_load};
use crate::{browse, decks, review, settings, statistics, sync};

/// Timers: the toast deadline, the study clock, the pending window write, and
/// background sync progress.
pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    changed |= poll_desktop_theme(state, tx);
    changed |= poll_startup(state, now, tx);
    changed |= poll_startup_load(state);
    changed |= poll_scheduler(state);
    changed |= poll_pending_scene(state, tx);
    changed |= poll_settings(state);
    changed |= poll_collection_stamp(state);
    changed |= poll_toast_expiry(state, now, tx);
    changed |= poll_subsystems(state, now, tx);
    changed |= poll_nav(state, now);
    // The readout takes a new line twice a second, and only that line commits, and only on a
    // window that is already drawing: the frames behind it are read, never requested.
    #[cfg(feature = "frame-hud")]
    {
        let screen = super::hud::Screen {
            size: [state.width, state.height],
            scale: tx.scale(),
        };
        changed |= state.hud.poll(now, screen);
    }
    if let Some(due) = state.persist_if_changed() {
        tx.wake_at(due);
    }
    if changed {
        tx.request_poll();
    }
    changed
}

/// Steps a collapse or expand of the navigation rail.
fn poll_nav(state: &mut State, now: f64) -> bool {
    let animations = state.animations();
    state.nav.poll(now, animations)
}

/// Takes a switch in the desktop's own appearance, so its colours land on one
/// frame like a picked theme's do. Says whether the appearance changed.
fn poll_desktop_theme(state: &mut State, tx: &mut Tx) -> bool {
    let Some(reported) = state.reported_dark.get() else {
        return false;
    };
    let changed = reported != state.system_dark.get();
    state.system_dark.set(reported);
    // Every frame, not only a switch: the first frame takes the desktop's own
    // look without asking here, and a scene can pick a theme, so the appearance
    // the last commit drew can differ without this noticing.
    state.land_theme_change(tx);
    changed
}

/// Adopts the weights the optimizer fitted while the window was open, so this
/// session schedules with them instead of waiting for the next launch.
fn poll_scheduler(state: &mut State) -> bool {
    let fitted = state
        .scheduler_update
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(params) = fitted else {
        return false;
    };
    state
        .options
        .fsrs_params
        .clone_from(&params.weights().to_vec());
    state.options.fsrs_decay = params.decay();
    state
        .last_saved
        .fsrs_params
        .clone_from(&state.options.fsrs_params);
    state.last_saved.fsrs_decay = state.options.fsrs_decay;
    state.scheduler = ranki_core::from_settings(&state.options);
    true
}

/// Advances the clock and starts the work owed on the first frame.
fn poll_startup(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    state.clock = now;
    if !state.started {
        state.started = true;
        if state.sync_at_startup {
            sync::start(state, tx);
        }
        sync::adopt_startup(state);
        return true;
    }
    false
}

/// Runs the scene work queued by the headless tooling.
fn poll_pending_scene(state: &mut State, tx: &mut Tx) -> bool {
    let Some(reveal) = state.pending_scene.take() else {
        return false;
    };
    review::start(state, None, tx);
    if reveal {
        review::reveal(state, tx);
    }
    true
}

fn poll_settings(state: &mut State) -> bool {
    let mut changed = false;
    if state.view == View::Settings && !state.settings.loaded {
        settings::refresh(state);
        changed = true;
    }
    changed |= settings::poll(state);
    changed
}

fn poll_collection_stamp(state: &mut State) -> bool {
    // The startup read owns the stamp until it lands.
    if state.startup_load.pending() || state.clock < state.collection_checked_at
    {
        return false;
    }
    state.collection_checked_at = state.clock + 1.0;
    // An import writes the collection from its own handle, and its own poll
    // reloads the screen when the file is done. A browse write moves the
    // stamp from another connection too, and its report is what reads it
    // back.
    if state.import_running
        || state.sync.busy()
        || state.browse.queue.pending() > 0
    {
        return false;
    }
    let stamp = current_stamp(state);
    if stamp == state.collection_modified {
        return false;
    }
    // The collection moved beside the window. Ranki itself does this too: the
    // startup optimizer writes fitted preset weights on its own connection.
    // Reloading the caches keeps the screens honest and costs the user
    // nothing, where blocking study until a manual reload would only punish
    // a write they never made.
    state.reload_collection();
    true
}

/// Retires expired toasts and schedules the next wake-up they need.
fn poll_toast_expiry(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    state.hold_toasts_open(now);
    let before = state.toasts.len();
    state.toasts.retain(|toast| toast.expires > now);
    let changed = state.toasts.len() != before;
    if state.toasts.is_empty() {
        state.toast_stack_expanded = false;
    }
    if let Some(next) = state
        .toasts
        .iter()
        .map(|toast| toast.expires)
        .min_by(f64::total_cmp)
    {
        tx.wake_at(next);
    }
    tx.wake_at(state.collection_checked_at);
    changed
}

fn poll_subsystems(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    changed |= state.view == View::Review && review::tick(state, now);
    changed |= browse::poll_writes(state, now, tx);
    changed |= browse::tick(state, now, tx);
    changed |= sync::poll(state, now, tx);
    changed |= decks::poll(state, tx);
    changed |= statistics::poll_with_tx(state, tx);
    changed
}
