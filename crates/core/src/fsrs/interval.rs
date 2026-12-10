//! The retention-to-interval formula Anki uses for FSRS reviews.

use crate::shared::as_i32;

use super::params::DEFAULT_DECAY;
use super::params::DEFAULT_DESIRED_RETENTION;
use super::params::MAX_DECAY;
use super::params::MAX_DESIRED_RETENTION;
use super::params::MIN_DECAY;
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

/// Raw Anki interval in days: `S / F * (DR^(-1/d) - 1)`.
///
/// A non-finite or non-positive `decay` falls back to `DEFAULT_DECAY`, and
/// anything outside Anki's range is clamped to it.
#[must_use]
pub fn raw_interval_days_for_stability(
    stability: f32,
    desired_retention: f32,
    decay: f32,
) -> f32 {
    let bounded_stability = if stability.is_finite() {
        stability.clamp(S_MIN, S_MAX)
    } else {
        S_MIN
    };
    let bounded_decay = if decay.is_finite() && decay > 0.0 {
        decay.clamp(MIN_DECAY, MAX_DECAY)
    } else {
        DEFAULT_DECAY
    };
    let retention = clamp_desired_retention(desired_retention);
    // The crate formula with the positive decay negated, operands in the
    // same order, so the result is bit-identical without building models.
    let neg_decay = -bounded_decay;
    let factor = (0.9_f32.ln() / neg_decay).exp() - 1.0;
    bounded_stability / factor * (retention.powf(1.0 / neg_decay) - 1.0)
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
