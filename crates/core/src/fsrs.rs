mod estimate;
mod interval;
mod load_balance;
pub mod memory;
pub mod params;
mod scheduler;

use crate::shared::ReviewTime;
use crate::shared::positive_factor;
use ranki_model::Rating;
use ranki_model::num::SECONDS_PER_DAY;
use ranki_model::num::f32_from_i64;
use ranki_model::num::f32_from_u32;
use ranki_model::num::wrapped_u32;

pub use estimate::CardMemory;
pub use estimate::EstimateInput;
pub use estimate::ReviewEstimator;
pub use estimate::card_memories;
pub use interval::IntervalPolicy;
pub use interval::clamp_desired_retention;
#[cfg(test)]
pub use interval::raw_interval_days_for_stability;
pub use params::ANKI_DEFAULT_PARAMS;
use params::DEFAULT_DECAY;
pub use params::FsrsParams;
pub use scheduler::FsrsPreset;
pub use scheduler::FsrsScheduler;

pub const RATINGS: [Rating; 4] =
    [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];

#[must_use]
pub fn card_elapsed_days(
    card: &ranki_model::Card,
    timing: &ranki_model::Timing,
) -> u32 {
    memory::CardData::parse(&card.data)
        .elapsed_days(card, ReviewTime::at(*timing))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardStamp {
    pub due: i64,
    pub interval: i64,
}

impl CardStamp {
    #[must_use]
    pub const fn new(due: i64, interval: i64) -> Self {
        Self { due, interval }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetrievabilityClock {
    pub today: i64,
    pub now: i64,
}

impl RetrievabilityClock {
    #[must_use]
    pub const fn new(today: i64, now: i64) -> Self {
        Self { today, now }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetrievabilityQuery<'a> {
    pub data: &'a str,
    pub stamp: CardStamp,
    pub clock: RetrievabilityClock,
}

impl<'a> RetrievabilityQuery<'a> {
    #[must_use]
    pub const fn new(
        data: &'a str,
        stamp: CardStamp,
        clock: RetrievabilityClock,
    ) -> Self {
        Self { data, stamp, clock }
    }
}

fn elapsed_secs(
    parsed: &memory::CardData<'_>,
    stamp: CardStamp,
    clock: RetrievabilityClock,
) -> u32 {
    if let Some(secs) = lrt_elapsed(parsed, clock.now) {
        return secs;
    }
    let now_u32 = wrapped_u32(clock.now);
    if stamp.due > 365_000 {
        let last =
            wrapped_u32(stamp.due).saturating_sub(wrapped_u32(stamp.interval));
        now_u32.saturating_sub(last)
    } else {
        let review_day =
            wrapped_u32(stamp.due).saturating_sub(wrapped_u32(stamp.interval));
        wrapped_u32(clock.today)
            .saturating_sub(review_day)
            .saturating_mul(86_400)
    }
}

fn lrt_elapsed(parsed: &memory::CardData<'_>, now: i64) -> Option<u32> {
    let last_review = parsed.stored_last_review_secs()?;
    Some(wrapped_u32(now).saturating_sub(wrapped_u32(last_review)))
}

fn stored_decay(parsed: &memory::CardData<'_>) -> f32 {
    parsed.decay_stamp().unwrap_or(DEFAULT_DECAY)
}

#[must_use]
pub fn card_retrievability(query: RetrievabilityQuery<'_>) -> Option<f32> {
    if query.data.is_empty() {
        return None;
    }
    let parsed = memory::CardData::parse(query.data);
    let state = parsed.memory?;
    let secs = elapsed_secs(&parsed, query.stamp, query.clock);
    Some(memory::retention_with_decay(
        state.stability,
        stored_decay(&parsed),
        secs,
    ))
}

#[must_use]
pub fn card_relative_retrievability(query: RetrievabilityQuery<'_>) -> f32 {
    let parsed = memory::CardData::parse(query.data);
    let stamp = query.stamp;
    let clock = query.clock;
    let base_secs = if stamp.due > 365_000 {
        wrapped_u32(clock.now).saturating_sub(wrapped_u32(stamp.due))
    } else {
        let review_day = stamp.due.saturating_sub(stamp.interval);
        wrapped_u32(clock.today)
            .saturating_sub(wrapped_u32(review_day))
            .saturating_mul(86_400)
    };
    let stored_desired = parsed.retention_stamp();
    if let (Some(state), Some(stored)) = (parsed.memory, stored_desired) {
        let desired = stored.max(0.0001);
        let decay = positive_factor(stored_decay(&parsed), DEFAULT_DECAY);
        let secs = lrt_elapsed(&parsed, clock.now).unwrap_or(base_secs);
        let current =
            memory::retention_with_decay(state.stability, decay, secs)
                .max(0.0001);
        let exponent = -1.0 / decay;
        return -(current.powf(exponent) - 1.0)
            / (desired.powf(exponent) - 1.0);
    }
    let days_elapsed = base_secs.div_euclid(SECONDS_PER_DAY);
    -(f32_from_u32(days_elapsed) + 0.001) / f32_from_i64(stamp.interval.max(1))
}
