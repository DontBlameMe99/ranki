//! FSRS weights, the retention-to-interval formula, memory state, and the
//! scheduler that ties them together.
//!
//! Memory state and the forgetting curve come from the `fsrs` crate, the same
//! model Anki ships. Learning steps, fuzz, and the queue rules around it are
//! Anki's scheduler, which the crate does not implement.

mod estimate;
mod interval;
mod load_balance;
mod memory;
mod params;
mod scheduler;

use crate::shared::positive_factor;
use fsrs::MemoryState;
use ranki_model::Rating;

pub use estimate::CardMemory;
pub use estimate::card_memories;
pub use estimate::estimated_reviews;
pub use interval::clamp_desired_retention;
pub use interval::interval_days_for_stability;
#[cfg(test)]
pub use interval::raw_interval_days_for_stability;
pub use params::ANKI_DEFAULT_PARAMS;
pub use params::DEFAULT_DECAY;
pub use params::FsrsParams;
pub use params::MAX_DESIRED_RETENTION;
pub use params::MIN_DESIRED_RETENTION;
pub use scheduler::FsrsPreset;
pub use scheduler::FsrsScheduler;

pub const RATINGS: [Rating; 4] =
    [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];

/// Starting stability and difficulty of a card answered with `rating` on its
/// first review.
#[must_use]
pub fn initial_memory(params: &FsrsParams, rating: Rating) -> (f32, f32) {
    let memory = memory::initial_memory(params, rating);
    (memory.stability, memory.difficulty)
}

/// Whole days since a card last review on the collection clock.
#[must_use]
pub fn card_elapsed_days(
    card: &ranki_model::Card,
    timing: &ranki_model::Timing,
) -> u32 {
    memory::CardData::parse(&card.data).elapsed_days(card, None, *timing)
}

/// Stored FSRS stability of a card, from its `cards.data` JSON.
#[must_use]
pub fn card_stability(data: &str) -> Option<f32> {
    memory::CardData::parse(data)
        .memory
        .map(|state| state.stability)
}

/// Probability a card with `stability` is still remembered `days` later.
#[must_use]
pub fn retrievability(params: &FsrsParams, stability: f32, days: u32) -> f32 {
    memory::retention(params, stability, days)
}

/// Memory after a review `days` after the last one.
#[expect(
    clippy::too_many_arguments,
    reason = "memory update needs the model, the state, the elapsed days and the rating"
)]
#[must_use]
pub fn review_memory(
    params: &FsrsParams,
    stability: f32,
    difficulty: f32,
    days: u32,
    rating: Rating,
) -> (f32, f32) {
    let memory = memory::update_memory(
        params,
        MemoryState {
            stability,
            difficulty,
        },
        days,
        rating,
    );
    (memory.stability, memory.difficulty)
}

/// Seconds elapsed since the last review, as Anki stored-state queries
/// derive them: stored last review time first, then due minus interval.
#[expect(
    clippy::cast_possible_truncation,
    reason = "Anki converts timestamps through u32 deliberately"
)]
#[expect(
    clippy::cast_sign_loss,
    reason = "Anki converts timestamps through u32 deliberately"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "elapsed derivation needs the data, due, interval and clock"
)]
fn elapsed_secs(
    parsed: &memory::CardData<'_>,
    due: i64,
    ivl: i64,
    today: i64,
    now: i64,
) -> u32 {
    if let Some(secs) = lrt_elapsed(parsed, now) {
        return secs;
    }
    let now_u32 = now as u32;
    if due > 365_000 {
        let last = (due as u32).saturating_sub(ivl as u32);
        now_u32.saturating_sub(last)
    } else {
        let review_day = (due as u32).saturating_sub(ivl as u32);
        (today as u32)
            .saturating_sub(review_day)
            .saturating_mul(86_400)
    }
}

/// Seconds since the stored last review time, when one is present.
#[expect(
    clippy::cast_possible_truncation,
    reason = "Anki converts timestamps through u32 deliberately"
)]
#[expect(
    clippy::cast_sign_loss,
    reason = "Anki converts timestamps through u32 deliberately"
)]
fn lrt_elapsed(parsed: &memory::CardData<'_>, now: i64) -> Option<u32> {
    let last_review = parsed.stored_last_review_secs()?;
    Some((now as u32).saturating_sub(last_review as u32))
}

fn stored_decay(parsed: &memory::CardData<'_>) -> f32 {
    parsed.decay_stamp().unwrap_or(DEFAULT_DECAY)
}

/// Current retrievability from stored card data, as Anki computes it for
/// filtered deck ordering. `due` is the home due, or the original due
/// when the card sits in a filtered deck. `None` without memory state.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the stored-state query needs the data, due, interval and clock"
)]
pub fn card_retrievability(
    data: &str,
    due: i64,
    ivl: i64,
    today: i64,
    now: i64,
) -> Option<f32> {
    if data.is_empty() {
        return None;
    }
    let parsed = memory::CardData::parse(data);
    let state = parsed.memory?;
    let secs = elapsed_secs(&parsed, due, ivl, today, now);
    Some(memory::retention_with_decay(
        state.stability,
        stored_decay(&parsed),
        secs,
    ))
}

/// Relative retrievability from stored card data, as Anki orders filtered
/// decks by it ascending. Cards without memory state or a stored desired
/// retention fall back to elapsed days over interval.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "day counts stay far below f32 exact integer range"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "the stored-state query needs the data, due, interval and clock"
)]
#[expect(
    clippy::integer_division,
    reason = "Anki fallback truncates elapsed seconds to whole days"
)]
pub fn card_relative_retrievability(
    data: &str,
    due: i64,
    ivl: i64,
    today: i64,
    now: i64,
) -> f32 {
    let parsed = memory::CardData::parse(data);
    let base_secs = if due > 365_000 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Anki converts timestamps through u32 deliberately"
        )]
        #[expect(
            clippy::cast_sign_loss,
            reason = "Anki converts timestamps through u32 deliberately"
        )]
        {
            (now as u32).saturating_sub(due as u32)
        }
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Anki converts day numbers through u32 deliberately"
        )]
        #[expect(
            clippy::cast_sign_loss,
            reason = "Anki converts day numbers through u32 deliberately"
        )]
        {
            let review_day = due.saturating_sub(ivl);
            (today as u32)
                .saturating_sub(review_day as u32)
                .saturating_mul(86_400)
        }
    };
    let stored_desired = parsed.retention_stamp();
    if let (Some(state), Some(stored)) = (parsed.memory, stored_desired) {
        let desired = stored.max(0.0001);
        let decay = positive_factor(stored_decay(&parsed), DEFAULT_DECAY);
        let secs = lrt_elapsed(&parsed, now).unwrap_or(base_secs);
        let current =
            memory::retention_with_decay(state.stability, decay, secs)
                .max(0.0001);
        let exponent = -1.0 / decay;
        return -(current.powf(exponent) - 1.0)
            / (desired.powf(exponent) - 1.0);
    }
    let days_elapsed = base_secs / 86_400;
    -((days_elapsed as f32) + 0.001) / (ivl.max(1) as f32)
}
