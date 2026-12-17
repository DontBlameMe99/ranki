use ranki_model::num::i32_from_f32;

use super::params::DEFAULT_DECAY;
use super::params::DEFAULT_DESIRED_RETENTION;
use super::params::MAX_DECAY;
use super::params::MAX_DESIRED_RETENTION;
use super::params::MIN_DECAY;
use super::params::MIN_DESIRED_RETENTION;
use super::params::S_MAX;
use super::params::S_MIN;

#[must_use]
pub const fn clamp_desired_retention(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_DESIRED_RETENTION, MAX_DESIRED_RETENTION)
    } else {
        DEFAULT_DESIRED_RETENTION
    }
}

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
    // Same operands, same order as the crate formula, for a bit-identical result.
    let neg_decay = -bounded_decay;
    let factor = (0.9_f32.ln() / neg_decay).exp() - 1.0;
    bounded_stability / factor * (retention.powf(1.0 / neg_decay) - 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntervalPolicy {
    desired_retention: f32,
    decay: f32,
    maximum_interval: i32,
}

impl IntervalPolicy {
    #[must_use]
    pub fn new(
        desired_retention: f32,
        decay: f32,
        maximum_interval: i32,
    ) -> Self {
        Self {
            desired_retention: clamp_desired_retention(desired_retention),
            decay,
            maximum_interval: maximum_interval.max(1),
        }
    }

    #[must_use]
    pub const fn desired_retention(self) -> f32 {
        self.desired_retention
    }

    #[must_use]
    pub const fn decay(self) -> f32 {
        self.decay
    }

    #[must_use]
    pub const fn maximum_interval(self) -> i32 {
        self.maximum_interval
    }

    #[must_use]
    pub fn raw_days(&self, stability: f32) -> f32 {
        raw_interval_days_for_stability(
            stability,
            self.desired_retention,
            self.decay,
        )
    }

    #[must_use]
    pub fn days(&self, stability: f32) -> i32 {
        let raw = self.raw_days(stability);
        let maximum = self.maximum_interval;
        if raw.is_nan() {
            return 1;
        }
        let rounded = if raw.is_infinite() {
            maximum
        } else {
            i32_from_f32(raw.round())
        };
        rounded.clamp(1, maximum)
    }
}
