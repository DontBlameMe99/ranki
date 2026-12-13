use fsrs::FSRS;
use fsrs::FSRS5_DEFAULT_DECAY;
use fsrs::check_and_fill_parameters;

pub const ANKI_DEFAULT_PARAMS: [f32; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722,
    0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425,
    0.0912, 0.0658, 0.1542,
];

pub const DEFAULT_DECAY: f32 = FSRS5_DEFAULT_DECAY;
pub const DEFAULT_DESIRED_RETENTION: f32 = 0.9;
pub const MIN_DESIRED_RETENTION: f32 = 0.7;
pub const MAX_DESIRED_RETENTION: f32 = 0.99;

const PARAMS_LEN: usize = 21;
const DECAY_INDEX: usize = PARAMS_LEN - 1;
pub(super) const MIN_DECAY: f32 = 0.1;
pub(super) const MAX_DECAY: f32 = 0.8;
pub(super) const S_MIN: f32 = 0.001;
pub(super) const S_MAX: f32 = 36_500.0;
const INIT_S_MAX: f32 = 100.0;
pub(super) const D_MIN: f32 = 1.0;
pub(super) const D_MAX: f32 = 10.0;

#[derive(Clone, Debug)]
pub struct FsrsParams {
    weights: [f32; PARAMS_LEN],
    decay: f32,
    model: FSRS,
    /// Cached operands, not fused coefficients, so results stay bit-identical to the crate formulas.
    forgetting_factor: f32,
    exp_w8: f32,
    failure_min_exp: f32,
    init_difficulty: [f32; 4],
    short_term_exp: [f32; 4],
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
    #[must_use]
    pub fn from_slice(values: &[f32]) -> Option<Self> {
        Self::from_filled(check_and_fill_parameters(values).ok()?)
    }

    #[must_use]
    pub const fn weights(&self) -> &[f32; PARAMS_LEN] {
        &self.weights
    }

    #[must_use]
    pub const fn decay(&self) -> f32 {
        self.decay
    }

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

    pub(super) const fn forgetting_factor(&self) -> f32 {
        self.forgetting_factor
    }

    pub(super) const fn exp_w8(&self) -> f32 {
        self.exp_w8
    }

    pub(super) const fn failure_min_exp(&self) -> f32 {
        self.failure_min_exp
    }

    pub(super) const fn neg_decay(&self) -> f32 {
        -self.decay
    }

    pub(super) fn init_difficulty(&self, rating_index: usize) -> f32 {
        self.init_difficulty
            .get(rating_index)
            .copied()
            .unwrap_or(0.0)
    }

    pub(super) fn short_term_exp(&self, rating_index: usize) -> f32 {
        self.short_term_exp
            .get(rating_index)
            .copied()
            .unwrap_or(0.0)
    }

    pub(super) fn weight(&self, index: usize) -> f32 {
        self.weights.get(index).copied().unwrap_or(0.0)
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

    #[expect(
        clippy::excessive_nesting,
        reason = "cached scalars fill in one indexed pass over the weights"
    )]
    fn from_weights(weights: [f32; PARAMS_LEN]) -> Self {
        // Clip here too: the step formulas read the stored weights directly, so the stored array must equal the crate model's array.
        let mut weights = weights;
        clip_parameters(&mut weights);
        let decay = weights.get(DECAY_INDEX).copied().unwrap_or(DEFAULT_DECAY);
        let weight = |index: usize| weights.get(index).copied().unwrap_or(0.0);
        let neg_decay = -decay;
        let mut init_difficulty = [0.0_f32; 4];
        let mut short_term_exp = [0.0_f32; 4];
        for rating_index in 0..4 {
            #[expect(
                clippy::cast_precision_loss,
                reason = "rating positions 0 to 3 are exact in f32"
            )]
            let step = rating_index as f32;
            if let Some(slot) = init_difficulty.get_mut(rating_index) {
                *slot = weight(4) - (weight(5) * step).exp() + 1.0;
            }
            if let Some(slot) = short_term_exp.get_mut(rating_index) {
                *slot = (weight(17) * (step + 1.0 - 3.0 + weight(18))).exp();
            }
        }
        Self {
            weights,
            decay,
            model: FSRS::new(&weights).unwrap_or_default(),
            forgetting_factor: (0.9_f32.ln() / neg_decay).exp() - 1.0,
            exp_w8: weight(8).exp(),
            failure_min_exp: (weight(17) * weight(18)).exp(),
            init_difficulty,
            short_term_exp,
        }
    }
}

fn clip_parameters(weights: &mut [f32; PARAMS_LEN]) {
    // One relearning step without the short-term floor: w19 clips to 0.0, not 0.01.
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
