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

use ranki_model::Rating;

pub use estimate::CardMemory;
pub use estimate::card_memories;
pub use estimate::estimated_reviews;
pub use interval::clamp_desired_retention;
pub use interval::interval_days_for_stability;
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
