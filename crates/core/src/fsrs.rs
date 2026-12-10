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
