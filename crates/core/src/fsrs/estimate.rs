use fsrs::MemoryState;
use ranki_model::Card;
use ranki_model::Timing;

use super::interval::interval_days_for_stability;
use super::memory::CardData;
use super::memory::next_state_one;
use super::params::FsrsParams;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardMemory {
    pub stability: f32,
    pub difficulty: f32,
    pub elapsed_days: u32,
}

#[must_use]
pub fn card_memories(cards: &[Card], timing: &Timing) -> Vec<CardMemory> {
    cards
        .iter()
        .filter(|card| card.queue.is_due())
        .filter_map(|card| {
            let parsed = CardData::parse(&card.data);
            let memory = parsed.memory?;
            Some(CardMemory {
                stability: memory.stability,
                difficulty: memory.difficulty,
                elapsed_days: parsed.elapsed_days(card, None, *timing),
            })
        })
        .collect()
}

#[expect(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    reason = "each card walks its own review chain until the window ends"
)]
#[must_use]
pub fn estimated_reviews(
    cards: &[CardMemory],
    retention: f32,
    params: &FsrsParams,
    maximum_interval: i32,
    horizon: usize,
) -> Vec<usize> {
    let mut counts = vec![0_usize; horizon];
    for card in cards {
        let mut memory = MemoryState {
            stability: card.stability,
            difficulty: card.difficulty,
        };
        let mut elapsed = card.elapsed_days;
        let mut day = 0_usize;
        loop {
            let interval = interval_days_for_stability(
                memory.stability,
                retention,
                params.decay(),
                maximum_interval,
            );
            let interval_days = u32::try_from(interval).unwrap_or(u32::MAX);
            let wait = usize::try_from(interval_days.saturating_sub(elapsed))
                .unwrap_or(usize::MAX);
            day = day.saturating_add(wait);
            let Some(slot) = counts.get_mut(day) else {
                break;
            };
            *slot = slot.saturating_add(1);
            let answered = elapsed.max(interval_days);
            // Good is rating index 2.
            memory =
                next_state_one(params, Some(memory), retention, answered, 2)
                    .memory;
            elapsed = 0;
        }
    }
    counts
}
