//! The retention-to-interval formula Anki uses for FSRS reviews.

use crate::shared::as_i32;
use crate::shared::positive_factor;

use super::params::DEFAULT_DECAY;
use super::params::DEFAULT_DESIRED_RETENTION;
use super::params::MAX_DESIRED_RETENTION;
use super::params::MIN_DESIRED_RETENTION;
use super::params::S_MAX;
use super::params::S_MIN;

/// Keeps desired retention inside Anki's preset range, falling back to 0.9.
#[must_use]
pub const fn clamp_desired_retention(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_DESIRED_RETENTION, MAX_DESIRED_RETENTION)
    } else {
        DEFAULT_DESIRED_RETENTION
    }
}

pub(super) fn forgetting_factor(decay: f32) -> f32 {
    (-0.9_f32.ln() / decay).exp() - 1.0
}

/// Raw Anki interval in days: `S / F * (DR^(-1/d) - 1)`.
#[must_use]
pub fn raw_interval_days_for_stability(
    stability: f32,
    desired_retention: f32,
    decay: f32,
) -> f32 {
    let effective_decay = positive_factor(decay, DEFAULT_DECAY);
    let factor = forgetting_factor(effective_decay);
    if !factor.is_finite() || factor <= 0.0 {
        return 0.0;
    }
    let bounded_stability = if stability.is_finite() {
        stability.clamp(S_MIN, S_MAX)
    } else {
        S_MIN
    };
    let retention = clamp_desired_retention(desired_retention);
    bounded_stability / factor * (retention.powf(-1.0 / effective_decay) - 1.0)
}

/// Rounded and bounded Anki interval without fuzz.
#[expect(
    clippy::too_many_arguments,
    reason = "the interval formula takes four scalar inputs"
)]
#[must_use]
pub fn interval_days_for_stability(
    stability: f32,
    desired_retention: f32,
    decay: f32,
    maximum_interval: i32,
) -> i32 {
    let raw =
        raw_interval_days_for_stability(stability, desired_retention, decay);
    let maximum = maximum_interval.max(1);
    if raw.is_nan() {
        return 1;
    }
    let rounded = if raw.is_infinite() {
        maximum
    } else {
        as_i32(raw.round())
    };
    rounded.clamp(1, maximum)
}
