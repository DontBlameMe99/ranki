//! FSRS memory state: stability and difficulty, and the `cards.data` JSON
//! that carries them.

use ranki_model::Card;
use ranki_model::Rating;
use ranki_model::Timing;
use serde_json::Map;
use serde_json::Value;

use crate::shared::as_f32;
use crate::shared::f32_from_f64;
use crate::shared::positive_factor;
use crate::shared::stored_last_review_secs;

use super::interval::clamp_desired_retention;
use super::interval::forgetting_factor;
use super::params::D_MAX;
use super::params::D_MIN;
use super::params::DEFAULT_DECAY;
use super::params::FsrsParams;
use super::params::S_MAX;
use super::params::S_MIN;

#[derive(Clone, Copy)]
pub(super) struct Memory {
    pub(super) stability: f32,
    pub(super) difficulty: f32,
}

pub(super) struct CardData {
    pub(super) object: Map<String, Value>,
    pub(super) memory: Option<Memory>,
}

impl CardData {
    pub(super) fn parse(data: &str) -> Self {
        let object: Map<String, Value> =
            serde_json::from_str(data).ok().unwrap_or_default();
        let memory = read_memory(&object);
        Self { object, memory }
    }

    pub(super) fn elapsed_days(
        card: &Card,
        last_review_secs: Option<i64>,
        timing: Timing,
    ) -> u32 {
        let last = stored_last_review_secs(card)
            .or(last_review_secs)
            .unwrap_or(card.modified);
        timing.elapsed_days_since(last)
    }
}

fn weight(params: &FsrsParams, index: usize) -> f32 {
    params.weights().get(index).copied().unwrap_or(0.0)
}

fn initial_difficulty(params: &FsrsParams, rating: Rating) -> f32 {
    let grade = f32::from(rating.code().saturating_sub(1));
    (weight(params, 4) - (weight(params, 5) * grade).exp() + 1.0)
        .clamp(D_MIN, D_MAX)
}

pub(super) fn initial_memory(params: &FsrsParams, rating: Rating) -> Memory {
    let index = usize::from(rating.code()).saturating_sub(1);
    Memory {
        stability: weight(params, index).clamp(S_MIN, S_MAX),
        difficulty: initial_difficulty(params, rating),
    }
}

fn next_difficulty(
    params: &FsrsParams,
    difficulty: f32,
    rating: Rating,
) -> f32 {
    let grade = f32::from(rating.code());
    let delta = -weight(params, 6) * (grade - 3.0);
    let damped = difficulty + delta * (10.0 - difficulty) / 9.0;
    (weight(params, 7) * initial_difficulty(params, Rating::Easy)
        + (1.0 - weight(params, 7)) * damped)
        .clamp(D_MIN, D_MAX)
}

fn retention(params: &FsrsParams, stability: f32, days: u32) -> f32 {
    let elapsed = as_f32(i32::try_from(days).unwrap_or(i32::MAX)).max(0.0);
    let decay = positive_factor(params.decay(), DEFAULT_DECAY);
    let factor = forgetting_factor(decay);
    if !factor.is_finite() || factor <= 0.0 || stability <= 0.0 {
        return 1.0;
    }
    (1.0 + factor * elapsed / stability).powf(-decay)
}

#[expect(
    clippy::too_many_arguments,
    reason = "memory update needs the model, state, elapsed days and rating"
)]
fn recall_stability(
    params: &FsrsParams,
    memory: Memory,
    retrievability: f32,
    rating: Rating,
) -> f32 {
    let hard = if rating == Rating::Hard {
        weight(params, 15)
    } else {
        1.0
    };
    let easy = if rating == Rating::Easy {
        weight(params, 16)
    } else {
        1.0
    };
    let increase = weight(params, 8).exp()
        * (11.0 - memory.difficulty)
        * memory.stability.powf(-weight(params, 9))
        * ((1.0 - retrievability) * weight(params, 10)).exp_m1()
        * hard
        * easy;
    memory.stability * (1.0 + increase)
}

fn forget_stability(
    params: &FsrsParams,
    memory: Memory,
    retrievability: f32,
) -> f32 {
    let long_term = weight(params, 11)
        * memory.difficulty.powf(-weight(params, 12))
        * ((memory.stability + 1.0).powf(weight(params, 13)) - 1.0)
        * ((1.0 - retrievability) * weight(params, 14)).exp();
    let short_term_cap =
        memory.stability / (weight(params, 17) * weight(params, 18)).exp();
    long_term.min(short_term_cap)
}

fn same_day_stability(
    params: &FsrsParams,
    stability: f32,
    rating: Rating,
) -> f32 {
    let grade = f32::from(rating.code());
    let raw_factor = (weight(params, 17) * (grade - 3.0 + weight(params, 18)))
        .exp()
        * stability.powf(-weight(params, 19));
    let factor = if rating.code() >= 2 {
        raw_factor.max(1.0)
    } else {
        raw_factor
    };
    (stability * factor).clamp(S_MIN, S_MAX)
}

#[expect(
    clippy::too_many_arguments,
    reason = "memory update needs the model, state, elapsed days and rating"
)]
pub(super) fn update_memory(
    params: &FsrsParams,
    memory: Memory,
    days: u32,
    rating: Rating,
) -> Memory {
    let difficulty = next_difficulty(params, memory.difficulty, rating);
    let stability = if days == 0 {
        same_day_stability(params, memory.stability, rating)
    } else {
        let retrievability = retention(params, memory.stability, days);
        let next = if rating == Rating::Again {
            forget_stability(params, memory, retrievability)
        } else {
            recall_stability(params, memory, retrievability, rating)
        };
        next.clamp(S_MIN, S_MAX)
    };
    Memory {
        stability,
        difficulty,
    }
}

const fn finite_f32(value: f64) -> Option<f32> {
    if value.is_finite() {
        Some(f32_from_f64(value))
    } else {
        None
    }
}

/// Reads the `s` and `d` fields Anki uses in `cards.data`.
fn read_memory(object: &Map<String, Value>) -> Option<Memory> {
    let stability = object.get("s")?.as_f64().and_then(finite_f32)?;
    let difficulty = object.get("d")?.as_f64().and_then(finite_f32)?;
    if stability <= 0.0 || difficulty <= 0.0 {
        return None;
    }
    Some(Memory {
        stability: stability.clamp(S_MIN, S_MAX),
        difficulty: difficulty.clamp(D_MIN, D_MAX),
    })
}

fn json_number(value: f32, decimals: usize) -> Value {
    let text = format!("{value:.decimals$}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}
fn rounded(value: f32, factor: f32) -> f32 {
    (value * factor).round() / factor
}

#[derive(Clone, Copy)]
pub(super) struct MemoryWrite {
    pub(super) desired_retention: f32,
    pub(super) decay: f32,
    pub(super) now_secs: i64,
}

pub(super) fn write_memory(
    mut object: Map<String, Value>,
    memory: Memory,
    write: MemoryWrite,
) -> String {
    let stability = rounded(memory.stability, 10_000.0);
    let difficulty = rounded(memory.difficulty, 1_000.0);
    let retention =
        rounded(clamp_desired_retention(write.desired_retention), 100.0);
    let rounded_decay =
        rounded(positive_factor(write.decay, DEFAULT_DECAY), 1_000.0);
    let _ = object.insert(String::from("s"), json_number(stability, 4));
    let _ = object.insert(String::from("d"), json_number(difficulty, 3));
    let _ = object.insert(String::from("dr"), json_number(retention, 2));
    let _ = object.insert(String::from("decay"), json_number(rounded_decay, 3));
    let _ = object.insert(String::from("lrt"), Value::from(write.now_secs));
    serde_json::to_string(&object).unwrap_or_default()
}
