use fsrs::MemoryState;
use ranki_model::Card;
use ranki_model::Rating;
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

#[derive(Clone, Copy, Debug)]
pub struct EstimateInput<'a> {
    pub cards: &'a [CardMemory],
    pub new_cards: usize,
    pub new_per_day: usize,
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

    #[must_use]
    pub fn estimated_due(
        &self,
        input: EstimateInput<'_>,
        horizon: usize,
    ) -> Vec<usize> {
        let mut counts = self.estimated_reviews(input.cards, horizon);
        if input.new_cards == 0 || input.new_per_day == 0 {
            return counts;
        }
        add_new_due(self, input, &mut counts);
        counts
    }
}

fn add_new_due(
    estimator: &ReviewEstimator<'_>,
    input: EstimateInput<'_>,
    counts: &mut [usize],
) {
    let initial = estimator.model.initial_memory(Rating::Good);
    let mut remaining = input.new_cards;
    for day in 0..counts.len() {
        let introduced = remaining.min(input.new_per_day);
        if introduced == 0 {
            break;
        }
        remaining = remaining.saturating_sub(introduced);
        let Some(slot) = counts.get_mut(day) else {
            break;
        };
        *slot = slot.saturating_add(introduced);
        let mut chain = ReviewChain::cohort(initial, day, introduced);
        while record_review(&mut chain, estimator, counts) {}
    }
}

struct ReviewChain {
    memory: MemoryState,
    elapsed: u32,
    day: usize,
    count: usize,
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
            count: 1,
        }
    }

    const fn cohort(
        memory: MemoryState,
        start_day: usize,
        count: usize,
    ) -> Self {
        Self {
            memory,
            elapsed: 0,
            day: start_day,
            count,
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
    *slot = slot.saturating_add(chain.count);
    true
}

#[cfg(test)]
mod tests {
    use super::EstimateInput;
    use super::ReviewEstimator;
    use crate::fsrs::FsrsParams;

    #[test]
    fn due_estimate_includes_new_cards_and_their_reviews() {
        let params = FsrsParams::default();
        let estimator = ReviewEstimator::new(&params, 0.9, 36_500);
        let input = EstimateInput {
            cards: &[],
            new_cards: 5,
            new_per_day: 2,
        };
        let counts = estimator.estimated_due(input, 7);
        assert!(counts[0] >= 2 && counts[1] >= 2);
        assert_eq!(counts[2], 3, "one new card and the first two reviews");
        assert_eq!(counts.iter().take(3).sum::<usize>(), 7);
    }
}
