//! FSRS weights: Anki's defaults and the conversions from older models.

/// Anki's default FSRS-6 parameters (21 weights, positive `w20` decay).
pub const ANKI_DEFAULT_PARAMS: [f32; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722,
    0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425,
    0.0912, 0.0658, 0.1542,
];

/// Decay used by FSRS-5 and the 17-weight FSRS-4.5 conversion.
pub const DEFAULT_DECAY: f32 = 0.5;
pub const DEFAULT_DESIRED_RETENTION: f32 = 0.9;
pub const MIN_DESIRED_RETENTION: f32 = 0.7;
pub const MAX_DESIRED_RETENTION: f32 = 0.99;

const FSRS4_PARAMS_LEN: usize = 17;
const FSRS5_PARAMS_LEN: usize = 19;
const FSRS6_PARAMS_LEN: usize = 21;
pub(super) const S_MIN: f32 = 0.001;
pub(super) const S_MAX: f32 = 36_500.0;
pub(super) const D_MIN: f32 = 1.0;
pub(super) const D_MAX: f32 = 10.0;

/// FSRS weights with the decay Anki derives from `w20`.
#[derive(Clone, Debug, PartialEq)]
pub struct FsrsParams {
    weights: [f32; FSRS6_PARAMS_LEN],
    decay: f32,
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
        match values.len() {
            0 => Some(Self::default()),
            FSRS4_PARAMS_LEN => Self::from_fsrs45(values.try_into().ok()?),
            FSRS5_PARAMS_LEN => Self::from_fsrs5(values.try_into().ok()?),
            FSRS6_PARAMS_LEN => Self::from_fsrs6(values.try_into().ok()?),
            _ => None,
        }
    }

    /// Converts fsrs-rs 17-weight FSRS-4.5 parameters to 21 weights.
    #[must_use]
    pub fn from_fsrs45(weights: &[f32; FSRS4_PARAMS_LEN]) -> Option<Self> {
        let w4 = *weights.get(4)?;
        let w5 = *weights.get(5)?;
        let w6 = *weights.get(6)?;
        let mut converted = [0.0_f32; FSRS6_PARAMS_LEN];
        converted
            .iter_mut()
            .zip(weights)
            .for_each(|(slot, value)| *slot = *value);
        *converted.get_mut(4)? = w4 + 2.0 * w5;
        *converted.get_mut(5)? = (3.0 * w5 + 1.0).ln() / 3.0;
        *converted.get_mut(6)? = w6 + 0.5;
        *converted.get_mut(20)? = DEFAULT_DECAY;
        Self::from_valid(converted)
    }

    /// Converts fsrs-rs 19-weight FSRS-5 parameters to 21 weights.
    #[must_use]
    pub fn from_fsrs5(weights: &[f32; FSRS5_PARAMS_LEN]) -> Option<Self> {
        let mut converted = [0.0_f32; FSRS6_PARAMS_LEN];
        converted
            .iter_mut()
            .zip(weights)
            .for_each(|(slot, value)| *slot = *value);
        *converted.get_mut(20)? = DEFAULT_DECAY;
        Self::from_valid(converted)
    }

    /// Uses fsrs-rs 21-weight FSRS-6 parameters directly.
    #[must_use]
    pub fn from_fsrs6(weights: &[f32; FSRS6_PARAMS_LEN]) -> Option<Self> {
        Self::from_valid(*weights)
    }

    #[must_use]
    pub const fn weights(&self) -> &[f32; FSRS6_PARAMS_LEN] {
        &self.weights
    }

    /// Positive decay derived from `w20` (0.5 for 17 and 19 weight models).
    #[must_use]
    pub const fn decay(&self) -> f32 {
        self.decay
    }

    /// Overrides the decay used by the interval formula and `w20`.
    #[must_use]
    pub fn with_decay(mut self, decay: f32) -> Self {
        let Some(slot) = self.weights.get_mut(FSRS6_PARAMS_LEN - 1) else {
            return self;
        };
        if decay.is_finite() && (0.1..=0.8).contains(&decay) {
            self.decay = decay;
            *slot = decay;
        }
        self
    }

    fn from_weights(weights: [f32; FSRS6_PARAMS_LEN]) -> Self {
        let decay = weights.get(20).copied().unwrap_or(DEFAULT_DECAY);
        Self { weights, decay }
    }

    fn from_valid(mut weights: [f32; FSRS6_PARAMS_LEN]) -> Option<Self> {
        if weights.iter().any(|weight| !weight.is_finite()) {
            return None;
        }
        let decay = weights.get(20).copied()?;
        if decay <= 0.0 {
            return None;
        }
        clip_parameters(&mut weights);
        Some(Self::from_weights(weights))
    }
}

fn clip_parameters(weights: &mut [f32; FSRS6_PARAMS_LEN]) {
    // fsrs-rs 6.6.2 clips with one relearning step and short-term stability
    // disabled, which leaves w19 free to be negative.
    let clamps: [(f32, f32); FSRS6_PARAMS_LEN] = [
        (S_MIN, S_MAX),
        (S_MIN, S_MAX),
        (S_MIN, S_MAX),
        (S_MIN, S_MAX),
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
        (0.0, 0.8),
        (0.1, 0.8),
    ];
    for (weight, (minimum, maximum)) in weights.iter_mut().zip(clamps) {
        *weight = (*weight).clamp(minimum, maximum);
    }
}
