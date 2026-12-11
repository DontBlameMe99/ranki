//! A modern spinner: one round-capped arc, like a loading ring with a gap.
//!
//! [`spinner`] draws the arc at rest. A caller that drags turns it with
//! `El::live_rotation`, so the arc follows the finger. [`spinning_spinner`]
//! turns on the shared render clock through a looping rotation track, for
//! work already running in the background.

use rune::{Color, El, LoopSpec};

use crate::icons::LOADER_CIRCLE;

/// Seconds one turn of [`spinning_spinner`] takes.
const SPIN_SECONDS: f64 = 1.0;

/// The spinner arc at rest.
#[must_use]
pub fn spinner(color: Color, size: f32) -> El {
    rune::icon(&LOADER_CIRCLE, size).color(color)
}

/// The spinner arc, turning continuously at one turn a second.
#[must_use]
pub fn spinning_spinner(color: Color, size: f32) -> El {
    spinner(color, size).looping(LoopSpec::rotation(SPIN_SECONDS))
}
