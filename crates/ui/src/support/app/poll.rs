use std::sync::PoisonError;

use rune::Tx;
use rune_kit as kit;

use super::{State, View, poll_startup_load};
use crate::current_stamp;
use crate::{browse, decks, review, settings, statistics, sync};

pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let scale = tx.scale();
    if (state.scale - scale).abs() > f32::EPSILON {
        state.scale = scale;
        changed = true;
    }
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

fn poll_nav(state: &mut State, now: f64) -> bool {
    let animations = state.animations();
    state.nav.poll(now, animations)
}

fn poll_desktop_theme(state: &mut State, tx: &mut Tx) -> bool {
    let Some(reported) = state.reported_dark.get() else {
        return false;
    };
    let changed = reported != state.system_dark.get();
    state.system_dark.set(reported);
    state.land_theme_change(tx);
    changed
}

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

fn poll_startup(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    state.clock = now;
    if !state.launch_started {
        state.launch_started = true;
        if state.sync_at_startup {
            sync::start(state, tx);
        }
        sync::adopt_startup(state);
        return true;
    }
    false
}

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
    if state.startup_load.pending() || state.clock < state.collection_checked_at
    {
        return false;
    }
    state.collection_checked_at = state.clock + 1.0;
    if state.import_running()
        || state.sync.busy()
        || state.browse.queue.pending() > 0
    {
        return false;
    }
    let stamp = current_stamp(state);
    if stamp == state.collection_modified {
        return false;
    }
    state.reload_collection();
    true
}

const TOAST_BAR_STEP: f64 = 1.0 / 30.0;

fn poll_toast_expiry(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut expired = false;
    if !state.toasts.entries().is_empty() {
        let before = state.toasts.entries().len();
        state.toast_event(kit::ToastEvent::Tick { now }, tx);
        expired = state.toasts.entries().len() != before;
        let running = state.toasts.entries().iter().any(|entry| {
            matches!(entry.timer, kit::ToastTimer::Running { .. })
        });
        if running {
            tx.wake_at(now + TOAST_BAR_STEP);
        }
        let bar_due = running && now >= state.toast_bar_at;
        if bar_due {
            state.toast_bar_at = now + TOAST_BAR_STEP;
        }
        if expired || bar_due {
            expired = true;
        }
    }
    if state.collection_checked_at.to_bits()
        != state.collection_wake_at.to_bits()
    {
        state.collection_wake_at = state.collection_checked_at;
        tx.wake_at(state.collection_checked_at);
    }
    expired
}

fn poll_subsystems(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    changed |= state.view == View::Review && review::tick(state, now);
    changed |= browse::poll_writes(state, now, tx);
    changed |= browse::tick(state, now, tx);
    changed |= sync::poll(state, now, tx);
    changed |= decks::poll(state);
    if state.view == View::Statistics && statistics::needs_refresh(state) {
        statistics::refresh(state, tx);
        changed = true;
    }
    changed |= statistics::poll_with_tx(state, tx);
    changed
}
