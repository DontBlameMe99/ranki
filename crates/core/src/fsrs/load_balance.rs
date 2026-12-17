use rand::SeedableRng as _;
use rand::distr::Distribution as _;
use rand::distr::weighted::WeightedIndex;
use rand::rngs::StdRng;
use ranki_model::LoadBalance;
use ranki_model::LoadBalanceDay;

use std::cmp::Ordering;

use crate::shared::IntervalBounds;
use crate::shared::fuzz_window;
use ranki_model::num::f32_from_u32;

const MAX_LOAD_BALANCE_INTERVAL: u32 = 90;

const SIBLING_DISTANCE: [i32; 11] = [-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5];
const SIBLING_WEIGHT: [f32; 11] =
    [1.0, 0.8, 0.6, 0.4, 0.2, 0.000_001, 0.2, 0.4, 0.6, 0.8, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EasyDay {
    Minimum,
    Reduced,
    Normal,
}

impl EasyDay {
    const fn weight(self) -> f32 {
        match self {
            Self::Minimum => 0.000_1,
            Self::Reduced => 0.5,
            Self::Normal => 1.0,
        }
    }
}

pub struct DayBalancer<'a> {
    load: &'a LoadBalance,
    seed: u64,
}

impl<'a> DayBalancer<'a> {
    #[must_use]
    pub const fn new(load: &'a LoadBalance, seed: u64) -> Self {
        Self { load, seed }
    }

    pub fn balanced_interval(
        &self,
        interval: f32,
        bounds: IntervalBounds,
    ) -> Option<u32> {
        let reach = MAX_LOAD_BALANCE_INTERVAL.saturating_add(1);
        if interval >= f32_from_u32(reach) || bounds.minimum() >= reach {
            return None;
        }
        let (before, after) =
            fuzz_window(interval, bounds.minimum(), bounds.maximum());
        let days = self.load.days.get(
            usize::try_from(before).ok()?..=usize::try_from(after).ok()?,
        )?;
        let counts: Vec<u32> = days.iter().map(|day| day.cards).collect();
        let easy_weights = easy_day_weights(self.load, days, &counts);
        let sibling_weights = sibling_weights(&self.load.days, before, after);
        let weights = counts
            .iter()
            .zip(easy_weights)
            .zip(sibling_weights)
            .enumerate()
            .map(|(index, ((&cards, easy), sibling))| {
                let target = before.saturating_add(u32::try_from(index).ok()?);
                Some(
                    CandidateDay {
                        target,
                        cards,
                        easy,
                        sibling,
                    }
                    .weight(),
                )
            })
            .collect::<Option<Vec<f32>>>()?;
        let weighted = WeightedIndex::new(&weights).ok()?;
        let mut rng = StdRng::seed_from_u64(self.seed);
        let picked = weighted.sample(&mut rng);
        before.checked_add(u32::try_from(picked).ok()?)
    }
}

struct CandidateDay {
    target: u32,
    cards: u32,
    easy: f32,
    sibling: f32,
}

impl CandidateDay {
    fn weight(self) -> f32 {
        if self.cards == 0 {
            return self.sibling * self.easy;
        }
        let count_weight = (1.0 / f32_from_u32(self.cards)).powf(2.15);
        let target_weight = (1.0 / f32_from_u32(self.target)).powi(3);
        count_weight * target_weight * self.sibling * self.easy
    }
}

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

fn reduced_day_is_full(total_cards: u32, cards: u32, total_share: f32) -> bool {
    let reduced = EasyDay::Reduced.weight();
    let other_cards = f32_from_u32(total_cards.saturating_sub(cards));
    let other_share = total_share - reduced;
    f32_from_u32(cards) / reduced > other_cards / other_share
}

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

fn easy_day(load: &LoadBalance, weekday: u8) -> EasyDay {
    let Some(percentage) = load.easy_days.get(usize::from(weekday)) else {
        return EasyDay::Normal;
    };
    if percentage.partial_cmp(&1.0) == Some(Ordering::Equal) {
        EasyDay::Normal
    } else if percentage.partial_cmp(&0.0) == Some(Ordering::Equal) {
        EasyDay::Minimum
    } else {
        EasyDay::Reduced
    }
}
