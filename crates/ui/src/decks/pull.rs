//! Pull to refresh on the phone decks page: the pull past the top edge, its
//! spinner, and the sync it starts on release.
//!
//! The scroll observer holds no app state. It moves the spinner's `Live`
//! values in the frame the finger moves them and keeps the depth of the pull
//! in hand in a cell, and that depth again once the finger lets go and the
//! edge spring takes the page back. Reduced motion clamps the scroll offset
//! to the edge before the observer runs, so the pull would never register:
//! a drag handler tracks the same depth from finger travel when the drag
//! starts at the top, and both share the cell. The poll reads the cell on a
//! following frame and dispatches the sync.

use std::{cell::Cell, rc::Rc};

use rune::{Drag, Live, Phase, ScrollPos, ScrollSource, Tx};

use crate::{
    app::{State as AppState, UiAction, View, dispatch},
    theme,
};

/// How far past the top edge, in presented points, a pull must reach before
/// letting go refreshes. The rubber band compresses finger travel to about
/// half at this depth, so the finger travels roughly twice this far.
pub(super) const THRESHOLD: f32 = 64.0;
/// Pull depth where the spinner starts to show. Before this it is still
/// above the page top, so a drag from the edge shows nothing yet.
const FADE_START: f32 = 16.0;
/// Pull depth where the spinner is fully shown.
const FADE_END: f32 = 44.0;
/// A held pull turns the spinner at most this many turns past the threshold.
const MAX_TURNS: f32 = 1.5;
/// How far the spinner drops with the pull, per presented point past the edge.
const DROP_PER_POINT: f32 = 1.3125;
/// The furthest the spinner drops, in points.
pub(super) const DROP_MAX: f32 = 84.0;
/// Where the spinner rests, its bottom at the page top. It drops in from
/// here as the pull deepens, reaching `DROP_MAX` at the threshold.
pub(super) const DROP_REST: f32 = -72.0;
/// The rubber-band curve the scroll touch pan applies, mirrored here so a
/// drag-tracked depth reads in the same presented points as overscroll.
const RUBBER_COEFF: f32 = 0.55;
const RUBBER_DIM: f32 = 300.0;

/// What the scroll observer has seen since the poll last looked.
#[derive(Clone, Copy, Default)]
pub(super) struct Track {
    /// Depth of the pull in hand past the top edge, in presented points.
    peak: f32,
    /// The peak of a pull the finger has let go of, waiting for the poll.
    released: f32,
    /// The scroll viewport stands at its top edge, so a drag starting now can
    /// pull. Set from every observer tell, first one included.
    at_top: bool,
    /// The drag in hand started at the top and still counts toward the pull.
    drag_pull: bool,
    /// Depth tracked from drag travel while `drag_pull`, in presented points.
    drag_depth: f32,
    /// The drag already recorded this release. The edge spring must not
    /// record it again once the poll has consumed it.
    drag_released: bool,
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
        let mut seen = track.get();
        seen.at_top = pos.offset[1] >= -0.5;
        // The first tell only says where the page stands. It must not undo a
        // pull already shown.
        if pos.source == ScrollSource::None {
            track.set(seen);
            return;
        }
        let dist = (-pos.offset[1]).max(0.0).max(if seen.drag_pull {
            seen.drag_depth
        } else {
            0.0
        });
        show(&spin, &fade, &drop, dist);
        match pos.source {
            ScrollSource::Direct => {
                // The depth in hand, not the furthest ever: dragging back
                // below the threshold before letting go cancels the pull.
                seen.peak = dist;
                seen.released = 0.0;
                seen.drag_released = false;
            }
            // The edge spring is bringing the page back: the finger let go.
            ScrollSource::EdgeReturn if seen.peak > 0.0 => {
                if !seen.drag_released {
                    seen.released = seen.peak;
                }
                seen.peak = 0.0;
            }
            _ => {}
        }
        track.set(seen);
    }
}

/// Turns, shows, and drops in the spinner for a pull at `dist` presented
/// points past the edge.
fn show(spin: &Live<f32>, fade: &Live<f32>, drop: &Live<[f32; 2]>, dist: f32) {
    spin.set((dist / THRESHOLD).min(MAX_TURNS) * std::f32::consts::TAU);
    fade.set(((dist - FADE_START) / (FADE_END - FADE_START)).clamp(0.0, 1.0));
    drop.set([0.0, (dist * DROP_PER_POINT).min(DROP_MAX) + DROP_REST]);
}

/// The drag handler for the decks page, tracking the pull from finger travel.
/// Under reduced motion the scroll offset never leaves the edge, so this is
/// the only depth source, and its release is the recorded one.
pub(super) fn drag(
    spin: Live<f32>,
    fade: Live<f32>,
    drop: Live<[f32; 2]>,
    track: Rc<Cell<Track>>,
) -> impl Fn(&mut Drag, &mut Tx) + 'static {
    move |drag: &mut Drag, tx: &mut Tx| {
        match drag.phase {
            Phase::Down => {
                let mut seen = track.get();
                seen.drag_pull = seen.at_top;
                seen.drag_depth = 0.0;
                seen.drag_released = false;
                track.set(seen);
            }
            Phase::Move => {
                let mut seen = track.get();
                if seen.drag_pull {
                    let raw = drag.dy.max(0.0);
                    seen.drag_depth = raw * RUBBER_COEFF
                        / (1.0 + raw * RUBBER_COEFF / RUBBER_DIM);
                    seen.peak = seen.drag_depth;
                    show(&spin, &fade, &drop, seen.drag_depth);
                }
                track.set(seen);
            }
            Phase::Up => {
                let mut seen = track.get();
                if !drag.cancelled()
                    && seen.drag_pull
                    && seen.drag_depth >= THRESHOLD
                {
                    seen.released = seen.drag_depth;
                    seen.drag_released = true;
                }
                seen.drag_depth = 0.0;
                seen.drag_pull = false;
                track.set(seen);
                // No edge spring follows a clamped drag, so rest the spinner
                // here. A sync the poll starts shows its own turning arc.
                spin.set(0.0);
                fade.set(0.0);
                drop.set([0.0, DROP_REST]);
            }
        }
        tx.live_only();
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
        ..Track::default()
    });
    state.decks_ui.pull_armed = true;
    state.decks_ui.pull_spin.set(4.2);
    state.decks_ui.pull_fade.set(1.0);
    state.decks_ui.pull_drop.set([0.0, 12.0]);
}
