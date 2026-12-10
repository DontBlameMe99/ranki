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

#[cfg(test)]
mod tests {
    use ranki_model::LoadBalance;
    use ranki_model::LoadBalanceDay;

    use proptest::collection::vec;
    use proptest::prelude::*;

    use crate::shared::fuzz_window;

    use super::balanced_interval;
    use super::easy_day_weights;
    use super::sibling_weights;

    /// A window where every day is a Monday with nothing due.
    fn empty_window(days: usize) -> LoadBalance {
        LoadBalance {
            days: vec![LoadBalanceDay::default(); days],
            easy_days: Vec::new(),
        }
    }

    fn window(rows: &[(u32, u8)]) -> LoadBalance {
        LoadBalance {
            days: rows
                .iter()
                .map(|&(cards, weekday)| LoadBalanceDay {
                    cards,
                    weekday,
                    sibling: false,
                })
                .collect(),
            easy_days: Vec::new(),
        }
    }

    #[test]
    fn a_window_without_days_leaves_the_interval_alone() {
        let load = empty_window(0);
        assert_eq!(balanced_interval(&load, 1, 10.0, 1, 36_500), None);
    }

    #[test]
    fn days_come_from_the_fuzz_window() {
        let load = empty_window(40);
        for seed in 0..64 {
            let day = balanced_interval(&load, seed, 7.0, 1, 36_500);
            assert!((5..=9).contains(&day.expect("balanced")), "seed {seed}");
        }
    }

    #[test]
    fn a_short_interval_cannot_move() {
        let load = empty_window(5);
        assert_eq!(balanced_interval(&load, 3, 1.0, 1, 36_500), Some(1));
        assert_eq!(balanced_interval(&load, 3, 2.0, 1, 36_500), Some(2));
    }

    #[test]
    fn busy_days_are_avoided() {
        let mut load = window(&[(0, 0); 40]);
        if let Some(day) = load.days.get_mut(7) {
            day.cards = 20;
        }
        for seed in 0..64 {
            let day = balanced_interval(&load, seed, 7.0, 1, 36_500);
            assert_ne!(day, Some(7), "seed {seed}");
        }
    }

    #[test]
    fn intervals_past_the_reach_are_left_to_fuzz() {
        let load = empty_window(120);
        assert_eq!(balanced_interval(&load, 1, 91.0, 1, 36_500), None);
        assert!(balanced_interval(&load, 1, 90.0, 1, 36_500).is_some());
        assert_eq!(balanced_interval(&load, 1, 10.0, 91, 36_500), None);
    }

    #[test]
    fn nothing_is_placed_past_the_maximum() {
        let load = empty_window(40);
        for seed in 0..64 {
            let day = balanced_interval(&load, seed, 30.0, 1, 28);
            assert!(day.expect("balanced") <= 28, "seed {seed}");
        }
    }

    #[test]
    fn percentage_buckets_follow_anki() {
        let load = LoadBalance {
            days: Vec::new(),
            easy_days: vec![0.0, 0.5, 1.0, 0.25, 0.999, 0.75, 1.0],
        };
        let days: Vec<LoadBalanceDay> = (0..7)
            .map(|weekday| LoadBalanceDay {
                cards: 0,
                weekday,
                sibling: false,
            })
            .collect();
        let counts = [0_u32; 7];
        assert_eq!(
            easy_day_weights(&load, &days, &counts),
            [0.000_1, 0.5, 1.0, 0.5, 0.5, 0.5, 1.0]
        );
    }

    #[test]
    fn a_reduced_day_stops_once_it_is_full() {
        let load = LoadBalance {
            days: Vec::new(),
            easy_days: vec![1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0],
        };
        let days: Vec<LoadBalanceDay> = (0..7)
            .map(|weekday| LoadBalanceDay {
                cards: 0,
                weekday,
                sibling: false,
            })
            .collect();
        let quiet = [0_u32; 7];
        assert_eq!(
            easy_day_weights(&load, &days, &quiet).get(1).copied(),
            Some(0.5)
        );
        let mut busy = [0_u32; 7];
        if let Some(count) = busy.get_mut(1) {
            *count = 30;
        }
        assert_eq!(
            easy_day_weights(&load, &days, &busy).get(1).copied(),
            Some(0.000_1)
        );
        assert_eq!(
            easy_day_weights(&load, &days, &busy).get(2).copied(),
            Some(1.0)
        );
    }

    #[test]
    fn easy_days_steer_the_pick() {
        // Every day holds one review and only Monday is normal, so the
        // balanced day is the Monday inside the window.
        let mut load = window(&[(1, 1); 40]);
        if let Some(day) = load.days.get_mut(7) {
            day.weekday = 0;
        }
        load.easy_days = vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let picks = (0..256)
            .filter(|seed| {
                balanced_interval(&load, *seed, 7.0, 1, 36_500) == Some(7)
            })
            .count();
        assert!(picks >= 200, "the normal weekday was picked {picks} times");
    }

    #[test]
    fn siblings_are_pushed_apart() {
        let mut days = vec![LoadBalanceDay::default(); 20];
        if let Some(day) = days.get_mut(10) {
            day.sibling = true;
        }
        let weights = sibling_weights(&days, 5, 15);
        assert_eq!(weights.get(5).copied(), Some(0.000_001));
        assert_eq!(weights.get(4).copied(), Some(0.2));
        assert_eq!(weights.get(6).copied(), Some(0.2));
        assert_eq!(weights.first().copied(), Some(1.0));
        assert_eq!(weights.get(10).copied(), Some(1.0));
    }

    // 5fa24574: the balanced pick always lands inside the fuzz window, and
    // intervals past the reach (or with a minimum past it) are left to
    // plain fuzz.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn balanced_pick_stays_in_the_fuzz_window(
            counts in vec(0u32..50, 120),
            weekdays in vec(0u8..7, 120),
            siblings in vec(any::<bool>(), 120),
            easy in vec(0u32..11, 0..=7),
            seed in any::<u64>(),
            interval_milli in 100u32..20_001,
            minimum in 1u32..120,
            span in 0u32..36_500,
        ) {
            let load = LoadBalance {
                days: counts
                    .iter()
                    .zip(&weekdays)
                    .zip(&siblings)
                    .map(|((&cards, &weekday), &sibling)| LoadBalanceDay {
                        cards,
                        weekday,
                        sibling,
                    })
                    .collect(),
                easy_days: easy
                    .iter()
                    .map(|&tenths| {
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "generated test values stay small and exact"
                        )]
                        {
                            tenths as f32 / 10.0
                        }
                    })
                    .collect(),
            };
            #[expect(
                clippy::cast_precision_loss,
                reason = "generated test values stay small and exact"
            )]
            let interval = interval_milli as f32 / 100.0;
            let maximum = minimum.saturating_add(span);
            let picked = balanced_interval(&load, seed, interval, minimum, maximum);
            if interval >= 91.0 || minimum >= 91 {
                prop_assert_eq!(picked, None);
            } else {
                let day = picked.expect("a reachable interval balances to a day");
                let (lower, upper) = fuzz_window(interval, minimum, maximum);
                prop_assert!(
                    (lower..=upper).contains(&day),
                    "{} outside {}..={} for interval {}",
                    day,
                    lower,
                    upper,
                    interval
                );
            }
        }
    }
}
