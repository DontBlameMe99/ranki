//! Anki's load balancer: pick the day a review card lands on.
//!
//! Every day inside the fuzz window gets a weight. Days that already hold
//! reviews weigh less, and the preset's easy days can turn a day off. One
//! seeded draw then picks the day, so the answer buttons and the stored due
//! date always agree.

use rand::SeedableRng as _;
use rand::distr::Distribution as _;
use rand::distr::weighted::WeightedIndex;
use rand::rngs::StdRng;
use ranki_model::LoadBalance;
use ranki_model::LoadBalanceDay;

use crate::shared::as_f32_u32;
use crate::shared::fuzz_window;

/// Past this many days Anki stops balancing; reviews are sparse there.
const MAX_LOAD_BALANCE_INTERVAL: u32 = 90;

/// Anki's weight multipliers for days near a sibling note.
const SIBLING_DISTANCE: [i32; 11] = [-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5];
const SIBLING_WEIGHT: [f32; 11] =
    [1.0, 0.8, 0.6, 0.4, 0.2, 0.000_001, 0.2, 0.4, 0.6, 0.8, 1.0];

/// Anki's three choices for one weekday.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EasyDay {
    Minimum,
    Reduced,
    Normal,
}

impl EasyDay {
    /// The multiplier this choice applies to a day's weight.
    const fn weight(self) -> f32 {
        match self {
            // Not zero, so a preset with every day at minimum still balances.
            Self::Minimum => 0.000_1,
            Self::Reduced => 0.5,
            Self::Normal => 1.0,
        }
    }
}

/// Picks a due day for `interval` from the days in its fuzz window.
///
/// `None` leaves the interval to plain fuzzing: an interval past the load
/// balancer's reach, or a window with no days to spread over.
#[expect(
    clippy::too_many_arguments,
    reason = "balancing one interval needs its day bounds and seed"
)]
pub fn balanced_interval(
    load: &LoadBalance,
    seed: u64,
    interval: f32,
    minimum: u32,
    maximum: u32,
) -> Option<u32> {
    let reach = MAX_LOAD_BALANCE_INTERVAL.saturating_add(1);
    if interval >= as_f32_u32(reach) || minimum >= reach {
        return None;
    }
    let (before, after) = fuzz_window(interval, minimum, maximum);
    let days = load
        .days
        .get(usize::try_from(before).ok()?..=usize::try_from(after).ok()?)?;
    let counts: Vec<u32> = days.iter().map(|day| day.cards).collect();
    let easy_weights = easy_day_weights(load, days, &counts);
    let sibling_weights = sibling_weights(&load.days, before, after);
    let weights = counts
        .iter()
        .zip(easy_weights)
        .zip(sibling_weights)
        .enumerate()
        .map(|(index, ((&cards, easy), sibling))| {
            let target = before.saturating_add(u32::try_from(index).ok()?);
            Some(interval_weight(cards, target, easy, sibling))
        })
        .collect::<Option<Vec<f32>>>()?;
    let weighted = WeightedIndex::new(&weights).ok()?;
    let mut rng = StdRng::seed_from_u64(seed);
    let picked = weighted.sample(&mut rng);
    before.checked_add(u32::try_from(picked).ok()?)
}

/// Anki weighs a day down by its review count and by how soon it is, then
/// scales that by the easy-days and sibling multipliers.
#[expect(
    clippy::too_many_arguments,
    reason = "one day's weight needs its count, day and both modifiers"
)]
fn interval_weight(
    cards: u32,
    target: u32,
    easy_weight: f32,
    sibling_weight: f32,
) -> f32 {
    if cards == 0 {
        return sibling_weight * easy_weight;
    }
    let count_weight = (1.0 / as_f32_u32(cards)).powf(2.15);
    let target_weight = (1.0 / as_f32_u32(target)).powi(3);
    count_weight * target_weight * sibling_weight * easy_weight
}

/// Turns the preset's easy days into one weight per day in the window.
fn easy_day_weights(
    load: &LoadBalance,
    days: &[LoadBalanceDay],
    counts: &[u32],
) -> Vec<f32> {
    let total_cards: u32 = counts.iter().copied().sum();
    let total_share: f32 = days
        .iter()
        .map(|day| easy_day(load, day.weekday).weight())
        .sum();
    days.iter()
        .zip(counts)
        .map(|(day, &cards)| {
            let choice = easy_day(load, day.weekday);
            if choice == EasyDay::Reduced
                && reduced_day_is_full(total_cards, cards, total_share)
            {
                EasyDay::Minimum.weight()
            } else {
                choice.weight()
            }
        })
        .collect()
}

/// A reduced day gives up once it holds more than the share the week leaves
/// it, so easy days lower a day instead of moving its reviews elsewhere.
fn reduced_day_is_full(total_cards: u32, cards: u32, total_share: f32) -> bool {
    let reduced = EasyDay::Reduced.weight();
    let other_cards = as_f32_u32(total_cards.saturating_sub(cards));
    let other_share = total_share - reduced;
    as_f32_u32(cards) / reduced > other_cards / other_share
}

/// Days around a sibling are nudged away from it, so two cards of one note
/// rarely land together.
fn sibling_weights(
    days: &[LoadBalanceDay],
    before: u32,
    after: u32,
) -> Vec<f32> {
    let length = usize::try_from(after.saturating_sub(before))
        .unwrap_or_default()
        .saturating_add(1);
    let mut weights = vec![1.0_f32; length];
    let start = i32::try_from(before).unwrap_or(i32::MAX);
    for (index, _) in days.iter().enumerate().filter(|(_, day)| day.sibling) {
        nudge_around_sibling(&mut weights, index, start);
    }
    weights
}

/// Multiplies the weight of the days within reach of one sibling day.
fn nudge_around_sibling(weights: &mut [f32], index: usize, start: i32) {
    let day = i32::try_from(index).unwrap_or(i32::MAX);
    for (distance, factor) in SIBLING_DISTANCE.iter().zip(SIBLING_WEIGHT) {
        let offset = day.saturating_add(*distance).saturating_sub(start);
        let Some(weight) = usize::try_from(offset)
            .ok()
            .and_then(|day| weights.get_mut(day))
        else {
            continue;
        };
        *weight *= factor;
    }
}

/// Anki's three-valued reading of one weekday's percentage.
#[expect(
    clippy::float_cmp,
    reason = "Anki matches the stored percentage exactly"
)]
fn easy_day(load: &LoadBalance, weekday: u8) -> EasyDay {
    let Some(percentage) = load.easy_days.get(usize::from(weekday)) else {
        return EasyDay::Normal;
    };
    if *percentage == 1.0 {
        EasyDay::Normal
    } else if *percentage == 0.0 {
        EasyDay::Minimum
    } else {
        EasyDay::Reduced
    }
}
