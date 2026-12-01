//! FSRS weights: Anki's defaults and the conversions from older models.

use fsrs::FSRS;
use fsrs::FSRS5_DEFAULT_DECAY;
use fsrs::check_and_fill_parameters;

/// Anki's default FSRS-6 parameters (21 weights, positive `w20` decay).
pub const ANKI_DEFAULT_PARAMS: [f32; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722,
    0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425,
    0.0912, 0.0658, 0.1542,
];

/// Decay used by FSRS-5 and the 17-weight FSRS-4.5 conversion.
pub const DEFAULT_DECAY: f32 = FSRS5_DEFAULT_DECAY;
pub const DEFAULT_DESIRED_RETENTION: f32 = 0.9;
pub const MIN_DESIRED_RETENTION: f32 = 0.7;
pub const MAX_DESIRED_RETENTION: f32 = 0.99;

const PARAMS_LEN: usize = 21;
const FSRS4_PARAMS_LEN: usize = 17;
const FSRS5_PARAMS_LEN: usize = 19;
const DECAY_INDEX: usize = PARAMS_LEN - 1;
pub(super) const MIN_DECAY: f32 = 0.1;
pub(super) const MAX_DECAY: f32 = 0.8;
pub(super) const S_MIN: f32 = 0.001;
pub(super) const S_MAX: f32 = 36_500.0;
const INIT_S_MAX: f32 = 100.0;
pub(super) const D_MIN: f32 = 1.0;
pub(super) const D_MAX: f32 = 10.0;

/// FSRS weights with the decay Anki derives from `w20`.
#[derive(Clone, Debug)]
pub struct FsrsParams {
    weights: [f32; PARAMS_LEN],
    decay: f32,
    model: FSRS,
}

impl PartialEq for FsrsParams {
    fn eq(&self, other: &Self) -> bool {
        self.weights == other.weights
    }
}

impl Default for FsrsParams {
    fn default() -> Self {
        Self::from_weights(ANKI_DEFAULT_PARAMS)
    }
}

impl FsrsParams {
    /// Accepts 0 (defaults), 17 (FSRS-4.5), 19 (FSRS-5) or 21 (FSRS-6) weights.
    #[must_use]
    pub fn from_slice(values: &[f32]) -> Option<Self> {
        Self::from_filled(check_and_fill_parameters(values).ok()?)
    }

    /// Converts fsrs-rs 17-weight FSRS-4.5 parameters to 21 weights.
    #[must_use]
    pub fn from_fsrs45(weights: &[f32; FSRS4_PARAMS_LEN]) -> Option<Self> {
        Self::from_filled(check_and_fill_parameters(weights).ok()?)
    }

    /// Converts fsrs-rs 19-weight FSRS-5 parameters to 21 weights.
    #[must_use]
    pub fn from_fsrs5(weights: &[f32; FSRS5_PARAMS_LEN]) -> Option<Self> {
        Self::from_filled(check_and_fill_parameters(weights).ok()?)
    }

    /// Uses fsrs-rs 21-weight FSRS-6 parameters directly.
    #[must_use]
    pub fn from_fsrs6(weights: &[f32; PARAMS_LEN]) -> Option<Self> {
        Self::from_filled(check_and_fill_parameters(weights).ok()?)
    }

    #[must_use]
    pub const fn weights(&self) -> &[f32; PARAMS_LEN] {
        &self.weights
    }

    /// Positive decay derived from `w20` (0.5 for 17 and 19 weight models).
    #[must_use]
    pub const fn decay(&self) -> f32 {
        self.decay
    }

    /// Overrides the decay used by the interval formula and `w20`.
    #[must_use]
    pub fn with_decay(self, decay: f32) -> Self {
        if !decay.is_finite() || !(MIN_DECAY..=MAX_DECAY).contains(&decay) {
            return self;
        }
        let mut weights = self.weights;
        if let Some(slot) = weights.get_mut(DECAY_INDEX) {
            *slot = decay;
        }
        Self::from_weights(weights)
    }

    pub(super) const fn model(&self) -> &FSRS {
        &self.model
    }

    fn from_filled(filled: Vec<f32>) -> Option<Self> {
        let mut weights: [f32; PARAMS_LEN] = filled.try_into().ok()?;
        if weights.iter().any(|weight| !weight.is_finite()) {
            return None;
        }
        if weights.get(DECAY_INDEX).copied()? <= 0.0 {
            return None;
        }
        clip_parameters(&mut weights);
        Some(Self::from_weights(weights))
    }

    /// The model refuses non-finite weights, and `from_filled` and `with_decay`
    /// have already ruled those out, so the fallback only satisfies the
    /// `Result`.
    fn from_weights(weights: [f32; PARAMS_LEN]) -> Self {
        Self {
            weights,
            decay: weights.get(DECAY_INDEX).copied().unwrap_or(DEFAULT_DECAY),
            model: FSRS::new(&weights).unwrap_or_default(),
        }
    }
}

fn clip_parameters(weights: &mut [f32; PARAMS_LEN]) {
    // fsrs-rs clips for one relearning step and without the short-term
    // stability floor, so w19 clips to 0.0 instead of 0.01.
    let clamps: [(f32, f32); PARAMS_LEN] = [
        (S_MIN, INIT_S_MAX),
        (S_MIN, INIT_S_MAX),
        (S_MIN, INIT_S_MAX),
        (S_MIN, INIT_S_MAX),
        (D_MIN, D_MAX),
        (0.001, 4.0),
        (0.001, 4.0),
        (0.001, 0.75),
        (0.0, 4.5),
        (0.0, 0.8),
        (0.001, 3.5),
        (0.001, 5.0),
        (0.001, 0.25),
        (0.001, 0.9),
        (0.0, 4.0),
        (0.0, 1.0),
        (1.0, 6.0),
        (0.0, 2.0),
        (0.0, 2.0),
        (0.0, MAX_DECAY),
        (MIN_DECAY, MAX_DECAY),
    ];
    for (weight, (minimum, maximum)) in weights.iter_mut().zip(clamps) {
        *weight = (*weight).clamp(minimum, maximum);
    }
}
