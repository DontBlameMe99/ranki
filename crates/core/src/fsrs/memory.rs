//! FSRS memory state: stability and difficulty, and the `cards.data` JSON
//! that carries them.

use fsrs::ItemState;
use fsrs::MemoryState;
use fsrs::NextStates;
use fsrs::current_retrievability;
use ranki_model::Card;
use ranki_model::CardType;
use ranki_model::Rating;
use ranki_model::Timing;
use serde_json::Map;
use serde_json::Value;

use crate::shared::as_f32_u32;
use crate::shared::f32_from_f64;
use crate::shared::positive_factor;
use crate::shared::stored_last_review_secs;

use super::interval::clamp_desired_retention;
use super::interval::raw_interval_days_for_stability;
use super::params::D_MAX;
use super::params::D_MIN;
use super::params::DEFAULT_DECAY;
use super::params::DEFAULT_DESIRED_RETENTION;
use super::params::FsrsParams;
use super::params::S_MAX;
use super::params::S_MIN;

pub(super) struct CardData {
    pub(super) object: Map<String, Value>,
    pub(super) memory: Option<MemoryState>,
}

/// The `cards.data` object for a stored payload. Objects keep every key,
/// including ones this build does not read. A payload that is not a JSON
/// object (invalid JSON, an array, a scalar) is kept whole under
/// `_rankiRaw` so the next write merges the known keys beside it instead
/// of replacing the payload with them. The wrapped form parses back as an
/// ordinary object, so it is not wrapped twice.
fn object_from_data(data: &str) -> Map<String, Value> {
    if data.is_empty() {
        return Map::new();
    }
    match serde_json::from_str::<Value>(data) {
        Ok(Value::Object(object)) => object,
        Ok(value) => {
            let mut object = Map::new();
            let _ = object.insert(String::from("_rankiRaw"), value);
            object
        }
        Err(_) => {
            let mut object = Map::new();
            let _ = object.insert(
                String::from("_rankiRaw"),
                Value::String(data.to_owned()),
            );
            object
        }
    }
}
impl CardData {
    pub(super) fn parse(data: &str) -> Self {
        let object = object_from_data(data);
        let memory = read_memory(&object);
        Self { object, memory }
    }

    /// Records the new-queue position the first time a new card leaves it.
    ///
    /// The position is the card's due, unless the card sits in a filtered
    /// deck: there Anki gathered it with a negative due and kept its real
    /// position in `original_due`. Both are clamped at zero, and the
    /// position is kept afterwards.
    pub(super) fn with_original_position(
        mut self,
        card: &Card,
        filtered: bool,
    ) -> Self {
        if card.card_type != CardType::New || self.object.contains_key("pos") {
            return self;
        }
        let gathered = filtered && card.original_due != 0;
        let due = if gathered {
            card.original_due
        } else {
            card.due
        };
        let _ = self
            .object
            .insert(String::from("pos"), Value::from(due.max(0)));
        self
    }

    pub(super) fn elapsed_days(
        card: &Card,
        last_review_secs: Option<i64>,
        timing: Timing,
    ) -> u32 {
        // The caller's explicit last review time wins over the stored stamp.
        let last = last_review_secs
            .or_else(|| stored_last_review_secs(card))
            .unwrap_or(card.modified);
        timing.elapsed_days_since(last)
    }
}

/// Memory state and raw interval for each rating, from one model pass.
///
/// `current` is `None` for a card's first review. The error arm cannot fire:
/// the model clamps stability and difficulty into their ranges and only
/// rejects non-finite state, which the constructors and `read_memory` have
/// already ruled out. It exists because the call returns a `Result`.
#[expect(
    clippy::too_many_arguments,
    reason = "a model pass needs the model, state, retention and elapsed days"
)]
pub(super) fn next_states(
    params: &FsrsParams,
    current: Option<MemoryState>,
    desired_retention: f32,
    days: u32,
) -> [ItemState; 4] {
    let retention = clamp_desired_retention(desired_retention);
    let states = params
        .model()
        .next_states(current, retention, days)
        .unwrap_or_else(|_| {
            let memory = current.unwrap_or(MemoryState {
                stability: S_MIN,
                difficulty: D_MIN,
            });
            let state = ItemState {
                memory,
                interval: raw_interval_days_for_stability(
                    memory.stability,
                    retention,
                    params.decay(),
                ),
            };
            NextStates {
                again: state.clone(),
                hard: state.clone(),
                good: state.clone(),
                easy: state,
            }
        });
    [states.again, states.hard, states.good, states.easy]
}

/// The memory state one rating produces, out of a model pass.
const fn state_for(
    [again, hard, good, easy]: [ItemState; 4],
    rating: Rating,
) -> MemoryState {
    match rating {
        Rating::Again => again.memory,
        Rating::Hard => hard.memory,
        Rating::Good => good.memory,
        Rating::Easy => easy.memory,
    }
}

/// Memory of a new card answered with `rating` on its first review.
pub(super) fn initial_memory(
    params: &FsrsParams,
    rating: Rating,
) -> MemoryState {
    state_for(
        next_states(params, None, DEFAULT_DESIRED_RETENTION, 0),
        rating,
    )
}

/// Memory after a review `days` after the last one.
#[expect(
    clippy::too_many_arguments,
    reason = "the update takes the model, the current state, the days and the rating"
)]
pub(super) fn update_memory(
    params: &FsrsParams,
    current: MemoryState,
    days: u32,
    rating: Rating,
) -> MemoryState {
    state_for(
        next_states(params, Some(current), DEFAULT_DESIRED_RETENTION, days),
        rating,
    )
}

/// Probability a card with `stability` is still remembered `days` later.
///
/// The curve depends on stability and decay only, so the difficulty passed to
/// the crate's formula is a placeholder.
pub(super) fn retention(params: &FsrsParams, stability: f32, days: u32) -> f32 {
    if !stability.is_finite() || stability <= 0.0 {
        return 1.0;
    }
    let state = MemoryState {
        stability,
        difficulty: D_MIN,
    };
    let decay = positive_factor(params.decay(), DEFAULT_DECAY);
    current_retrievability(state, as_f32_u32(days), decay)
}

const fn finite_f32(value: f64) -> Option<f32> {
    if value.is_finite() {
        Some(f32_from_f64(value))
    } else {
        None
    }
}

/// Reads the `s` and `d` fields Anki uses in `cards.data`.
fn read_memory(object: &Map<String, Value>) -> Option<MemoryState> {
    let stability = object.get("s")?.as_f64().and_then(finite_f32)?;
    let difficulty = object.get("d")?.as_f64().and_then(finite_f32)?;
    if stability <= 0.0 || difficulty <= 0.0 {
        return None;
    }
    Some(MemoryState {
        stability: stability.clamp(S_MIN, S_MAX),
        difficulty: difficulty.clamp(D_MIN, D_MAX),
    })
}

fn json_number(value: f32, decimals: usize) -> Value {
    let text = format!("{value:.decimals$}");
    text.parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
        .map_or(Value::Null, Value::Number)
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
/// True when stored retention and decay already match a preset.
///
/// Rescheduling rewrites both stamps, so a repeat pass at unchanged
/// preset values finds this and leaves the card alone. Cards written
/// before these stamps existed simply run once and gain them.
pub(super) fn memory_matches_preset(
    object: &Map<String, Value>,
    retention: f32,
    decay: f32,
) -> bool {
    let Some(stored_retention) = object.get("dr").and_then(Value::as_f64)
    else {
        return false;
    };
    let Some(stored_decay) = object.get("decay").and_then(Value::as_f64) else {
        return false;
    };
    let expected_retention =
        f64::from(rounded(clamp_desired_retention(retention), 100.0));
    let expected_decay =
        f64::from(rounded(positive_factor(decay, DEFAULT_DECAY), 1_000.0));
    (stored_retention - expected_retention).abs() < 1e-6
        && (stored_decay - expected_decay).abs() < 1e-6
}

pub(super) fn write_memory(
    mut object: Map<String, Value>,
    memory: MemoryState,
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

/// Card data after a preview answer: the memory state stays untouched, and
/// Anki still records the decay it would schedule with.
pub(super) fn write_decay(data: &str, decay: f32) -> String {
    let mut object = object_from_data(data);
    let rounded_decay = rounded(positive_factor(decay, DEFAULT_DECAY), 1_000.0);
    let _ = object.insert(String::from("decay"), json_number(rounded_decay, 3));
    serde_json::to_string(&object).unwrap_or_default()
}
