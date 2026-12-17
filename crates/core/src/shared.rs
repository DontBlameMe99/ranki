use ranki_model::next_id;

use rand::RngExt as _;
use rand::SeedableRng as _;
use rand::rngs::StdRng;
use ranki_model::{
    Card, CardQueue, CardType, Rating, RevLog, RevLogKind, ReviewDecision,
    Timing,
};

use ranki_model::num::SECONDS_PER_DAY;
use ranki_model::num::f32_from_i32;
use ranki_model::num::f32_from_u32;
use ranki_model::num::i32_from_f32;

pub const INITIAL_CARD_FACTOR: u32 = 2_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewTime {
    pub timing: Timing,
    pub last_review_secs: Option<i64>,
}

impl ReviewTime {
    #[must_use]
    pub const fn new(timing: Timing, last_review_secs: Option<i64>) -> Self {
        Self {
            timing,
            last_review_secs,
        }
    }

    #[must_use]
    pub const fn at(timing: Timing) -> Self {
        Self {
            timing,
            last_review_secs: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewAnswer {
    pub rating: Rating,
    pub time: ReviewTime,
    pub answer_ms: u32,
}

impl ReviewAnswer {
    #[must_use]
    pub const fn new(rating: Rating, time: ReviewTime) -> Self {
        Self {
            rating,
            time,
            answer_ms: 0,
        }
    }

    #[must_use]
    pub const fn with_answer_ms(mut self, answer_ms: u32) -> Self {
        self.answer_ms = answer_ms;
        self
    }
}

pub struct ReviewContext<'card> {
    pub card: &'card Card,
    pub rating: Rating,
    pub time: ReviewTime,
    pub answer_ms: u32,
}

impl<'card> ReviewContext<'card> {
    #[must_use]
    pub const fn from_answer(card: &'card Card, answer: ReviewAnswer) -> Self {
        Self {
            card,
            rating: answer.rating,
            time: answer.time,
            answer_ms: answer.answer_ms,
        }
    }

    #[must_use]
    pub const fn timing(&self) -> Timing {
        self.time.timing
    }
}

pub struct ReviewOutcome {
    pub card_type: CardType,
    pub queue: CardQueue,
    pub due: i64,
    /// Days, or zero while learning.
    pub card_interval: i32,
    /// Days, or negative seconds while learning.
    pub interval: i32,
    pub lapses: u32,
    pub left: u32,
    /// Ease factor, in thousandths.
    pub card_factor: u32,
    /// Difficulty factor, in thousandths.
    pub revlog_factor: u32,
    pub data: String,
    pub kind: RevLogKind,
    pub last_interval: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepMode {
    Learning,
    Relearning,
}

impl StepMode {
    #[must_use]
    pub const fn card_type(self) -> CardType {
        match self {
            Self::Learning => CardType::Learning,
            Self::Relearning => CardType::Relearning,
        }
    }

    #[must_use]
    pub const fn is_relearning(self) -> bool {
        matches!(self, Self::Relearning)
    }
}

pub struct StepConfig<'steps> {
    pub steps: &'steps [u32],
    pub mode: StepMode,
    pub graduation_interval: i32,
    /// In thousandths.
    pub initial_ease: u32,
    pub card_factor: u32,
    pub revlog_factor: u32,
    pub data: String,
}

#[derive(Clone, Copy)]
pub struct FuzzInput {
    pub interval: f32,
    pub bounds: IntervalBounds,
    pub card_id: i64,
    pub reps: u32,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntervalBounds {
    minimum: u32,
    maximum: u32,
}

impl IntervalBounds {
    #[must_use]
    pub const fn new(minimum: u32, maximum: u32) -> Self {
        let capped = if maximum == 0 { 1 } else { maximum };
        let floor = if minimum > capped { capped } else { minimum };
        Self {
            minimum: floor,
            maximum: capped,
        }
    }

    #[must_use]
    pub const fn minimum(self) -> u32 {
        self.minimum
    }

    #[must_use]
    pub const fn maximum(self) -> u32 {
        self.maximum
    }

    #[must_use]
    pub const fn clamp(self, value: f32) -> f32 {
        value.clamp(f32_from_u32(self.minimum), f32_from_u32(self.maximum))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RatingSlot(usize);

impl RatingSlot {
    pub const AGAIN: Self = Self(0);
    pub const HARD: Self = Self(1);
    pub const GOOD: Self = Self(2);
    pub const EASY: Self = Self(3);
    pub const ALL: [Self; 4] =
        [Self::AGAIN, Self::HARD, Self::GOOD, Self::EASY];

    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        if index < 4 { Some(Self(index)) } else { None }
    }

    #[must_use]
    pub const fn from_rating(rating: Rating) -> Self {
        match rating {
            Rating::Again => Self::AGAIN,
            Rating::Hard => Self::HARD,
            Rating::Good => Self::GOOD,
            Rating::Easy => Self::EASY,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }

    #[must_use]
    pub const fn index_value(self) -> f32 {
        match self.0 {
            0 => 0.0,
            1 => 1.0,
            2 => 2.0,
            _ => 3.0,
        }
    }

    #[must_use]
    pub const fn rating_value(self) -> f32 {
        match self.0 {
            0 => 1.0,
            1 => 2.0,
            2 => 3.0,
            _ => 4.0,
        }
    }
}

pub const fn is_schedulable(card: &Card) -> bool {
    card.queue.is_due()
}

pub fn remaining_steps(left: u32, total: usize) -> usize {
    let cap = u32::try_from(total).unwrap_or(u32::MAX);
    usize::try_from((left % 1_000).min(cap)).unwrap_or(total)
}

pub fn step_position(left: u32, total: usize) -> usize {
    remaining_steps(left, total).max(1)
}

fn half_sum(first: u64, second: u64) -> Option<u32> {
    let half = first.saturating_add(second).div_euclid(2);
    u32::try_from(half).ok()
}

const fn maybe_round_in_days(seconds: u32) -> u32 {
    if seconds <= SECONDS_PER_DAY {
        return seconds;
    }
    let half = SECONDS_PER_DAY.div_euclid(2);
    let days = seconds.saturating_add(half).div_euclid(SECONDS_PER_DAY);
    days.saturating_mul(SECONDS_PER_DAY)
}

fn first_step_hard_delay(steps: &[u32]) -> Option<u32> {
    let first = steps.first().copied().unwrap_or(60);
    let seconds = if let Some(second) = steps.get(1) {
        half_sum(u64::from(first), u64::from(*second))?
    } else {
        // Cap in u64 before casting back: a u32 cast first would fail above u32::MAX / 1.5 and graduate the card.
        let half = u64::from(first).saturating_mul(3).div_euclid(2);
        let capped = half.min(u64::from(first).saturating_add(86_400));
        u32::try_from(capped).unwrap_or(u32::MAX)
    };
    Some(maybe_round_in_days(seconds))
}

pub fn step_delay_seconds(
    steps: &[u32],
    remaining: usize,
    rating: Rating,
) -> Option<u32> {
    if steps.is_empty() || remaining == 0 {
        return None;
    }
    let index = steps.len().saturating_sub(remaining);
    match rating {
        Rating::Easy => None,
        Rating::Again => steps.first().copied(),
        Rating::Good => {
            if remaining <= 1 {
                None
            } else {
                steps.get(index.saturating_add(1)).copied()
            }
        }
        Rating::Hard => {
            if remaining >= steps.len() {
                first_step_hard_delay(steps)
            } else {
                steps.get(index).copied()
            }
        }
    }
}

fn current_step_seconds(steps: &[u32], remaining: usize) -> u32 {
    let index = steps.len().saturating_sub(remaining.min(steps.len()));
    steps.get(index).copied().unwrap_or(0)
}

#[must_use]
pub fn learning_delay_with_fuzz(card_id: i64, reps: u32, seconds: u32) -> u32 {
    if cfg!(test) {
        return seconds;
    }
    fuzzed_learning_delay(fuzz_seed(card_id, reps), seconds)
}

#[must_use]
pub fn fuzzed_learning_delay(seed: u64, seconds: u32) -> u32 {
    let extra = rounded_u32(
        (f32_from_i32(i32::try_from(seconds).unwrap_or(i32::MAX)) * 0.25)
            .min(300.0)
            .floor(),
    );
    let upper = seconds.saturating_add(extra);
    if upper <= seconds {
        seconds
    } else {
        StdRng::seed_from_u64(seed).random_range(seconds..upper)
    }
}

pub fn review_kind(ctx: &ReviewContext<'_>) -> RevLogKind {
    match ctx.card.card_type {
        CardType::New | CardType::Learning => RevLogKind::Learn,
        CardType::Relearning => RevLogKind::Relearn,
        // Lateness is measured against original_due for gathered cards; answering ahead of it is a cram answer, not a review.
        CardType::Review
            if ctx.card.original_deck_id != 0
                && ctx.card.original_due
                    > i64::from(ctx.timing().days_elapsed) =>
        {
            RevLogKind::Filtered
        }
        CardType::Review => RevLogKind::Review,
    }
}

fn current_last_interval(
    ctx: &ReviewContext<'_>,
    steps: &[u32],
    remaining: usize,
) -> i32 {
    match ctx.card.card_type {
        CardType::New => 0,
        CardType::Learning | CardType::Relearning => {
            i32::try_from(current_step_seconds(steps, remaining))
                .unwrap_or(i32::MAX)
                .saturating_neg()
        }
        CardType::Review => ctx.card.interval.max(0),
    }
}

#[must_use]
pub fn learning_placement(
    ctx: &ReviewContext<'_>,
    seconds: u32,
    steps_left: u32,
) -> (CardQueue, i64, i32, u32) {
    let until_rollover = ctx.timing().secs_until_rollover();
    let day = (seconds
        .saturating_sub(until_rollover)
        .div_euclid(SECONDS_PER_DAY))
    .saturating_add(1)
    .min(u32::try_from(i32::MAX).unwrap_or(u32::MAX));
    if seconds >= until_rollover {
        let days = i32::try_from(day).unwrap_or(i32::MAX);
        (
            CardQueue::DayLearning,
            ctx.timing().due_from_days(days),
            days,
            steps_left,
        )
    } else {
        let delay =
            learning_delay_with_fuzz(ctx.card.id, ctx.card.reps, seconds)
                .min(until_rollover.saturating_sub(1));
        (
            CardQueue::Learning,
            ctx.timing().now.saturating_add(i64::from(delay)),
            i32::try_from(seconds).unwrap_or(i32::MAX).saturating_neg(),
            steps_left,
        )
    }
}

pub fn step_outcome(
    ctx: &ReviewContext<'_>,
    config: StepConfig<'_>,
) -> ReviewOutcome {
    let total = config.steps.len();
    let remaining = if ctx.card.card_type == CardType::New {
        total
    } else {
        step_position(ctx.card.left, total)
    };
    let kind = review_kind(ctx);
    let last_interval = current_last_interval(ctx, config.steps, remaining);
    match step_delay_seconds(config.steps, remaining, ctx.rating) {
        Some(seconds) => {
            let remaining_u32 = u32::try_from(remaining).unwrap_or(u32::MAX);
            let steps_left = match ctx.rating {
                Rating::Again => u32::try_from(total).unwrap_or(u32::MAX),
                Rating::Hard => remaining_u32,
                Rating::Good => remaining_u32.saturating_sub(1),
                Rating::Easy => 0,
            };
            let (queue, due, interval, left) =
                learning_placement(ctx, seconds, steps_left);
            let card_interval =
                if config.mode.is_relearning() && ctx.rating == Rating::Again {
                    config.graduation_interval
                } else if config.mode.is_relearning() {
                    ctx.card.interval.max(0)
                } else {
                    0
                };
            ReviewOutcome {
                card_type: config.mode.card_type(),
                queue,
                due,
                card_interval,
                interval,
                lapses: 0,
                left,
                card_factor: config.card_factor,
                revlog_factor: config.revlog_factor,
                data: config.data,
                kind,
                last_interval,
            }
        }
        None => ReviewOutcome {
            card_type: CardType::Review,
            queue: CardQueue::Review,
            due: ctx.timing().due_from_days(config.graduation_interval),
            card_interval: config.graduation_interval,
            interval: config.graduation_interval,
            lapses: 0,
            left: 0,
            card_factor: if config.mode.is_relearning() {
                config.card_factor
            } else {
                config.initial_ease
            },
            revlog_factor: config.revlog_factor,
            data: config.data,
            kind,
            last_interval,
        },
    }
}

#[must_use]
pub fn unchanged(ctx: &ReviewContext<'_>) -> ReviewDecision {
    let timing = ctx.timing();
    let mut card = ctx.card.clone();
    card.usn = -1;
    let revlog = RevLog {
        id: next_id(timing.now.saturating_mul(1_000)),
        card_id: card.id,
        usn: -1,
        ease: ctx.rating.code(),
        interval: card.interval,
        last_interval: card.interval.max(0),
        factor: card.factor,
        time_ms: 0,
        kind: RevLogKind::Manual,
    };
    ReviewDecision {
        card,
        revlog,
        expected_modified: ctx.card.modified,
        expected_usn: ctx.card.usn,
    }
}

pub fn finish(
    ctx: &ReviewContext<'_>,
    outcome: ReviewOutcome,
) -> ReviewDecision {
    let timing = ctx.timing();
    let source = ctx.card;
    let card = Card {
        id: source.id,
        note_id: source.note_id,
        deck_id: source.deck_id,
        ordinal: source.ordinal,
        modified: timing.now,
        usn: -1,
        card_type: outcome.card_type,
        queue: outcome.queue,
        due: outcome.due,
        interval: outcome.card_interval,
        factor: outcome.card_factor,
        reps: source.reps.saturating_add(1),
        lapses: source.lapses.saturating_add(outcome.lapses),
        left: outcome.left,
        original_due: source.original_due,
        original_deck_id: source.original_deck_id,
        flags: source.flags,
        data: outcome.data,
    };

    let revlog = RevLog {
        id: next_id(timing.now.saturating_mul(1_000)),
        card_id: card.id,
        usn: -1,
        ease: ctx.rating.code(),
        interval: outcome.interval,
        last_interval: outcome.last_interval,
        factor: outcome.revlog_factor,
        time_ms: ctx.answer_ms,
        kind: outcome.kind,
    };
    ReviewDecision {
        card,
        revlog,
        expected_modified: ctx.card.modified,
        expected_usn: ctx.card.usn,
    }
}

pub fn positive_factor(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

#[must_use]
pub fn rounded_u32(value: f32) -> u32 {
    u32::try_from(i32_from_f32(value.round())).unwrap_or(0)
}

pub fn fuzz_seed(card_id: i64, reps: u32) -> u64 {
    u64::from_be_bytes(card_id.to_be_bytes()).wrapping_add(u64::from(reps))
}

#[must_use]
pub fn minimum_review_fuzz_interval(
    interval: f32,
    previous_interval: u32,
    maximum_interval: u32,
) -> u32 {
    let bounds = IntervalBounds::new(1, maximum_interval);
    let maximum = f32_from_u32(bounds.maximum());
    let upper = fuzz_bounds(interval.clamp(0.0, maximum), bounds).1;
    let rounded = rounded_u32(interval.round());
    if rounded > previous_interval {
        previous_interval.saturating_add(1).min(bounds.maximum())
    } else if previous_interval <= upper {
        previous_interval.min(bounds.maximum())
    } else {
        0
    }
}

fn fuzz_delta(interval: f32) -> f32 {
    if interval < 2.5 {
        return 0.0;
    }
    1.0 + 0.15 * (interval.min(7.0) - 2.5).max(0.0)
        + 0.10 * (interval.min(20.0) - 7.0).max(0.0)
        + 0.05 * (interval - 20.0).max(0.0)
}

fn fuzz_bounds(interval: f32, bounds: IntervalBounds) -> (u32, u32) {
    let delta = fuzz_delta(interval);
    let lower =
        rounded_u32(interval - delta).clamp(bounds.minimum(), bounds.maximum());
    let mut upper =
        rounded_u32(interval + delta).clamp(bounds.minimum(), bounds.maximum());
    if upper == lower && upper > 2 && upper < bounds.maximum() {
        upper = upper.saturating_add(1);
    }
    (lower, upper)
}

#[must_use]
pub fn fuzz_interval(input: FuzzInput) -> i32 {
    let bounds = input.bounds;
    let raw = bounds.clamp(input.interval);
    if !input.enabled {
        return i32::try_from(
            rounded_u32(raw.round()).clamp(bounds.minimum(), bounds.maximum()),
        )
        .unwrap_or(i32::MAX);
    }
    let (lower, upper) = fuzz_bounds(raw, bounds);
    if lower == upper {
        // One value in the window: the draw and the floor cannot move
        // the pick, so skip seeding the RNG.
        return i32::try_from(lower.clamp(bounds.minimum(), bounds.maximum()))
            .unwrap_or(i32::MAX);
    }
    let seed = fuzz_seed(input.card_id, input.reps);
    // A cache keyed by seed would grow by one entry per answered review forever.
    let factor = StdRng::seed_from_u64(seed).random_range(0.0..1.0);
    let span = f32_from_u32(upper.saturating_sub(lower).saturating_add(1));
    let picked = (f32_from_u32(lower) + factor * span).floor();
    i32::try_from(rounded_u32(picked).clamp(bounds.minimum(), bounds.maximum()))
        .unwrap_or(i32::MAX)
}

#[must_use]
pub fn fuzz_window(interval: f32, minimum: u32, maximum: u32) -> (u32, u32) {
    let bounds = IntervalBounds::new(minimum, maximum);
    fuzz_bounds(bounds.clamp(interval), bounds)
}

#[cfg(test)]
mod tests {
    use super::{IntervalBounds, fuzz_bounds, fuzz_delta};

    #[test]
    fn review_fuzz_bounds_match_anki() {
        assert_eq!(fuzz_delta(2.49), 0.0);
        assert_eq!(fuzz_bounds(2.49, IntervalBounds::new(1, 1000)), (2, 2));
        assert_eq!(fuzz_bounds(2.5, IntervalBounds::new(1, 1000)), (2, 4));
        assert_eq!(fuzz_bounds(7.0, IntervalBounds::new(1, 1000)), (5, 9));
        assert_eq!(fuzz_bounds(17.0, IntervalBounds::new(1, 1000)), (14, 20));
        assert_eq!(fuzz_bounds(37.0, IntervalBounds::new(1, 1000)), (33, 41));
    }
}
