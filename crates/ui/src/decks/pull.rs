//! Pull to refresh on the phone decks page: the pull past the top edge, its
//! spinner, and the sync it starts on release.
//!
//! The scroll observer holds no app state. It moves the spinner's `Live`
//! values in the frame the finger moves them and keeps two numbers in a
//! cell: the depth of the pull in hand, and that depth again once the finger
//! lets go and the edge spring takes the page back. The poll reads the cell
//! on a following frame and dispatches the sync.

use std::{cell::Cell, rc::Rc};

use rune::{Live, ScrollPos, ScrollSource, Tx};

use crate::{
    app::{State as AppState, UiAction, View, dispatch},
    theme,
};

/// How far past the top edge, in presented points, a pull must reach before
/// letting go refreshes. The rubber band compresses finger travel to about
/// half at this depth, so the finger travels roughly twice this far.
pub(super) const THRESHOLD: f32 = 64.0;
/// Pull depth at which the spinner is fully shown.
const FADE_AT: f32 = 40.0;
/// A held pull turns the spinner at most this many turns past the threshold.
const MAX_TURNS: f32 = 1.5;
/// How far the spinner drops with the pull, per presented point past the edge.
const DROP_PER_POINT: f32 = 0.4;
/// The furthest the spinner drops, in points.
const DROP_MAX: f32 = 30.0;
/// Where the spinner rests above the page top, in points. It drops in from
/// here as the pull deepens.
const DROP_REST: f32 = -18.0;

/// What the scroll observer has seen since the poll last looked.
#[derive(Clone, Copy, Default)]
pub(super) struct Track {
    /// Depth of the pull in hand past the top edge, in presented points.
    peak: f32,
    /// The peak of a pull the finger has let go of, waiting for the poll.
    released: f32,
}

/// Whether this window gets pull to refresh: a phone width with `AnkiWeb`
/// sync on and a sign-in to sync with. A conflict stands in the way of a
/// plain sync, so it hides the pull too.
pub(super) fn enabled(state: &AppState) -> bool {
    theme::is_mobile_width(state.width)
        && state.options.sync.enabled
        && state.sync.signed_in
        && state.sync.conflict.is_none()
}

/// The scroll observer for the decks page. Turns the spinner with the pull,
/// shows it as the pull deepens, and records the release for the poll.
pub(super) fn observe(
    spin: Live<f32>,
    fade: Live<f32>,
    drop: Live<[f32; 2]>,
    track: Rc<Cell<Track>>,
) -> impl Fn(ScrollPos) + 'static {
    move |pos: ScrollPos| {
        // The first tell only says where the page stands. It must not undo a
        // pull already shown.
        if pos.source == ScrollSource::None {
            return;
        }
        let dist = (-pos.offset[1]).max(0.0);
        spin.set((dist / THRESHOLD).min(MAX_TURNS) * std::f32::consts::TAU);
        fade.set((dist / FADE_AT).clamp(0.0, 1.0));
        drop.set([0.0, (dist * DROP_PER_POINT).min(DROP_MAX) + DROP_REST]);
        let mut seen = track.get();
        match pos.source {
            ScrollSource::Direct => {
                // The depth in hand, not the furthest ever: dragging back
                // below the threshold before letting go cancels the pull.
                seen.peak = dist;
                seen.released = 0.0;
                track.set(seen);
            }
            // The edge spring is bringing the page back: the finger let go.
            ScrollSource::EdgeReturn if seen.peak > 0.0 => {
                seen.released = seen.peak;
                seen.peak = 0.0;
                track.set(seen);
            }
            _ => {}
        }
    }
}

/// Starts the sync a released pull asked for, and says whether the screen
/// changed: the armed state flips at the threshold, and a started sync
/// shows its turning spinner.
pub(super) fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    if state.view != View::Decks || !enabled(state) {
        state.decks_ui.pull_track.set(Track::default());
        state.decks_ui.pull_armed = false;
        state.decks_ui.pull_spin.set(0.0);
        state.decks_ui.pull_fade.set(0.0);
        state.decks_ui.pull_drop.set([0.0, DROP_REST]);
        return false;
    }
    let mut seen = state.decks_ui.pull_track.get();
    let released = seen.released;
    seen.released = 0.0;
    state.decks_ui.pull_track.set(seen);
    let armed = seen.peak >= THRESHOLD;
    let mut changed = armed != state.decks_ui.pull_armed;
    state.decks_ui.pull_armed = armed;
    if released >= THRESHOLD && !state.sync.busy() && !state.import_running {
        dispatch(state, UiAction::SyncNow, tx);
        changed = true;
    }
    changed
}

/// Seeds a scene with a pull in hand past the refresh depth, recorded the
/// way the scroll observer records it, so the poll keeps it armed.
pub fn seed_for_scene(state: &mut AppState) {
    state.decks_ui.pull_track.set(Track {
        peak: THRESHOLD + 20.0,
        released: 0.0,
    });
    state.decks_ui.pull_armed = true;
    state.decks_ui.pull_spin.set(4.2);
    state.decks_ui.pull_fade.set(1.0);
    state.decks_ui.pull_drop.set([0.0, 12.0]);
}
