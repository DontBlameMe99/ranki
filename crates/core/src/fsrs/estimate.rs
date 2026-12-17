use fsrs::MemoryState;
use ranki_model::Card;
use ranki_model::Timing;

use super::interval::IntervalPolicy;
use super::interval::clamp_desired_retention;
use super::memory::CardData;
use super::memory::ReviewHistory;
use super::memory::ReviewModel;
use super::params::FsrsParams;
use crate::shared::RatingSlot;
use crate::shared::ReviewTime;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardMemory {
    pub stability: f32,
    pub difficulty: f32,
    pub elapsed_days: u32,
}

#[must_use]
pub fn card_memories(cards: &[Card], timing: &Timing) -> Vec<CardMemory> {
    let time = ReviewTime::at(*timing);
    cards
        .iter()
        .filter(|card| card.queue.is_due())
        .filter_map(|card| {
            let parsed = CardData::parse(&card.data);
            let memory = parsed.memory?;
            Some(CardMemory {
                stability: memory.stability,
                difficulty: memory.difficulty,
                elapsed_days: parsed.elapsed_days(card, time),
            })
        })
        .collect()
}

pub struct ReviewEstimator<'a> {
    model: ReviewModel<'a>,
    interval: IntervalPolicy,
}

impl<'a> ReviewEstimator<'a> {
    #[must_use]
    pub fn new(
        params: &'a FsrsParams,
        retention: f32,
        maximum_interval: i32,
    ) -> Self {
        let desired = clamp_desired_retention(retention);
        Self {
            model: ReviewModel::new(params, desired),
            interval: IntervalPolicy::new(
                desired,
                params.decay(),
                maximum_interval,
            ),
        }
    }

    #[must_use]
    pub fn estimated_reviews(
        &self,
        cards: &[CardMemory],
        horizon: usize,
    ) -> Vec<usize> {
        let mut counts = vec![0_usize; horizon];
        for card in cards {
            record_chain(card, self, &mut counts);
        }
        counts
    }
}

struct ReviewChain {
    memory: MemoryState,
    elapsed: u32,
    day: usize,
}

impl ReviewChain {
    const fn new(card: &CardMemory) -> Self {
        Self {
            memory: MemoryState {
                stability: card.stability,
                difficulty: card.difficulty,
            },
            elapsed: card.elapsed_days,
            day: 0,
        }
    }

    fn advance(&mut self, estimator: &ReviewEstimator<'_>) -> usize {
        let interval = estimator.interval.days(self.memory.stability);
        let interval_days = u32::try_from(interval).unwrap_or(u32::MAX);
        let wait = usize::try_from(interval_days.saturating_sub(self.elapsed))
            .unwrap_or(usize::MAX);
        self.day = self.day.saturating_add(wait);
        let answered = self.elapsed.max(interval_days);
        let history = ReviewHistory::new(Some(self.memory), answered);
        self.memory =
            estimator.model.next_state(history, RatingSlot::GOOD).memory;
        self.elapsed = 0;
        self.day
    }
}

fn record_chain(
    card: &CardMemory,
    estimator: &ReviewEstimator<'_>,
    counts: &mut [usize],
) {
    let mut chain = ReviewChain::new(card);
    while record_review(&mut chain, estimator, counts) {}
}

fn record_review(
    chain: &mut ReviewChain,
    estimator: &ReviewEstimator<'_>,
    counts: &mut [usize],
) -> bool {
    let day = chain.advance(estimator);
    let Some(slot) = counts.get_mut(day) else {
        return false;
    };
    *slot = slot.saturating_add(1);
    true
}
