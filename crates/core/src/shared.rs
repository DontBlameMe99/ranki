use ranki_model::next_id;

use rand::RngExt as _;
use rand::SeedableRng as _;
use rand::rngs::StdRng;
use ranki_model::{
    Card, CardQueue, CardType, Rating, RevLog, RevLogKind, ReviewDecision,
    Timing,
};
const I32_MAX_F32: f32 = 2_147_483_647.0;
const I32_MIN_F32: f32 = -2_147_483_648.0;
/// Anki's initial ease, in thousandths, for a card that graduates into review.
///
/// A deck preset's `initial_ease` defaults to this, and a store without a
/// preset keeps it.
pub const INITIAL_CARD_FACTOR: u32 = 2_500;

pub struct ReviewContext<'card> {
    pub card: &'card Card,
    pub rating: Rating,
    pub timing: Timing,
    pub last_review_secs: Option<i64>,
    pub answer_ms: u32,
}

pub struct ReviewOutcome {
    pub card_type: CardType,
    pub queue: CardQueue,
    pub due: i64,
    /// Interval written to the card: days, or zero while learning.
    pub card_interval: i32,
    /// Interval written to the review log: days or negative seconds.
    pub interval: i32,
    pub lapses: u32,
    pub left: u32,
    /// Ease factor written to the card, in thousandths.
    pub card_factor: u32,
    /// Difficulty factor written to the review log, in thousandths.
    pub revlog_factor: u32,
    pub data: String,
    pub kind: RevLogKind,
    pub last_interval: i32,
}

pub struct StepConfig<'steps> {
    pub steps: &'steps [u32],
    pub relearning: bool,
    pub graduation_interval: i32,
    /// Ease a graduating card takes, in thousandths.
    pub initial_ease: u32,
    pub card_factor: u32,
    pub revlog_factor: u32,
    pub data: String,
}

#[derive(Clone, Copy)]
pub struct FuzzInput {
    /// Raw, unrounded interval in days.
    pub interval: f32,
    pub minimum: u32,
    pub maximum: u32,
    pub card_id: i64,
    pub reps: u32,
    pub enabled: bool,
}

/// Suspended, buried and preview cards cannot be answered.
pub const fn is_schedulable(card: &Card) -> bool {
    card.queue.is_due()
}

/// Converts Anki's packed `left` value into a step count.
pub fn remaining_steps(left: u32, total: usize) -> usize {
    let cap = u32::try_from(total).unwrap_or(u32::MAX);
    usize::try_from((left % 1_000).min(cap)).unwrap_or(total)
}

pub fn step_position(left: u32, total: usize) -> usize {
    remaining_steps(left, total).max(1)
}

fn half_sum(first: u64, second: u64) -> Option<u32> {
    #[expect(
        clippy::integer_division,
        reason = "Anki averages adjacent learning steps"
    )]
    let half = first.saturating_add(second) / 2;
    u32::try_from(half).ok()
}

#[expect(
    clippy::integer_division,
    reason = "Anki rounds learning day delays to whole days"
)]
const fn maybe_round_in_days(seconds: u32) -> u32 {
    const DAY: u32 = 86_400;
    if seconds <= DAY {
        return seconds;
    }
    let half = DAY / 2;
    let days = seconds.saturating_add(half) / DAY;
    days.saturating_mul(DAY)
}

#[expect(
    clippy::integer_division,
    reason = "Anki averages adjacent learning steps"
)]
fn first_step_hard_delay(steps: &[u32]) -> Option<u32> {
    let first = steps.first().copied().unwrap_or(60);
    let seconds = if let Some(second) = steps.get(1) {
        half_sum(u64::from(first), u64::from(*second))?
    } else {
        // Cap in u64 before casting back. Casting the 1.5x average to u32
        // first fails above u32::MAX / 1.5 and would graduate the card.
        let half = u64::from(first).saturating_mul(3) / 2;
        let capped = half.min(u64::from(first).saturating_add(86_400));
        u32::try_from(capped).unwrap_or(u32::MAX)
    };
    Some(maybe_round_in_days(seconds))
}

/// `None` graduates the card; `Some` keeps it in a learning step.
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

/// Adds Anki's intraday learning fuzz to a step delay.
#[must_use]
pub fn learning_delay_with_fuzz(card_id: i64, reps: u32, seconds: u32) -> u32 {
    if cfg!(test) {
        return seconds;
    }
    fuzzed_learning_delay(fuzz_seed(card_id, reps), seconds)
}

/// Anki's intraday learning fuzz for one seed.
///
/// Adds up to 25% to the delay, but no more than five minutes.
#[must_use]
pub fn fuzzed_learning_delay(seed: u64, seconds: u32) -> u32 {
    let extra = as_u32(
        (as_f32(i32::try_from(seconds).unwrap_or(i32::MAX)) * 0.25)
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

pub fn stored_last_review_secs(card: &Card) -> Option<i64> {
    serde_json::from_str::<serde_json::Value>(&card.data)
        .ok()
        .and_then(|data| data.get("lrt").and_then(serde_json::Value::as_i64))
        // An lrt of 0 is the absence of a stamp, not a review at the epoch.
        .filter(|secs| *secs > 0)
}

pub fn review_kind(ctx: &ReviewContext<'_>) -> RevLogKind {
    match ctx.card.card_type {
        CardType::New | CardType::Learning => RevLogKind::Learn,
        CardType::Relearning => RevLogKind::Relearn,
        // Anki measures lateness against the due the card carries, and a
        // gathered card carries its home due in `original_due`. Answering it
        // ahead of that due is a cram answer, not a review.
        CardType::Review
            if ctx.card.original_deck_id != 0
                && ctx.card.original_due
                    > i64::from(ctx.timing.days_elapsed) =>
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

/// Converts a seconds-based learning interval into Anki's queue and due value.
#[expect(
    clippy::integer_division,
    reason = "Anki converts learning seconds to whole day numbers"
)]
pub fn learning_placement(
    ctx: &ReviewContext<'_>,
    seconds: u32,
    steps_left: u32,
) -> (CardQueue, i64, i32, u32) {
    let until_rollover = ctx.timing.secs_until_rollover();
    let day = (seconds.saturating_sub(until_rollover) / 86_400)
        .saturating_add(1)
        .min(u32::try_from(i32::MAX).unwrap_or(u32::MAX));
    if seconds >= until_rollover {
        let days = i32::try_from(day).unwrap_or(i32::MAX);
        (
            CardQueue::DayLearning,
            ctx.timing.due_from_days(days),
            days,
            steps_left,
        )
    } else {
        let delay =
            learning_delay_with_fuzz(ctx.card.id, ctx.card.reps, seconds)
                .min(until_rollover.saturating_sub(1));
        (
            CardQueue::Learning,
            ctx.timing.now.saturating_add(i64::from(delay)),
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
            let card_interval = if config.relearning {
                ctx.card.interval.max(0)
            } else {
                0
            };
            ReviewOutcome {
                card_type: if config.relearning {
                    CardType::Relearning
                } else {
                    CardType::Learning
                },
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
            due: ctx.timing.due_from_days(config.graduation_interval),
            card_interval: config.graduation_interval,
            interval: config.graduation_interval,
            lapses: 0,
            left: 0,
            // A card that graduates into review takes the preset's starting
            // ease, while a relearning card keeps the ease it already had.
            card_factor: if config.relearning {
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

/// Legacy decision for a card that cannot be answered.
#[must_use]
pub fn unchanged(ctx: &ReviewContext<'_>) -> ReviewDecision {
    let mut card = ctx.card.clone();
    card.usn = -1;
    let revlog = RevLog {
        id: next_id(ctx.timing.now.saturating_mul(1_000)),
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

/// The interval a rating would write to the review log.
#[must_use]
pub const fn preview_interval(outcome: &ReviewOutcome) -> i32 {
    outcome.interval
}

pub fn finish(
    ctx: &ReviewContext<'_>,
    outcome: ReviewOutcome,
) -> ReviewDecision {
    let mut card = ctx.card.clone();
    card.modified = ctx.timing.now;
    card.usn = -1;
    card.card_type = outcome.card_type;
    card.queue = outcome.queue;
    card.due = outcome.due;
    card.interval = outcome.card_interval;
    card.factor = outcome.card_factor;
    card.reps = card.reps.saturating_add(1);
    card.lapses = card.lapses.saturating_add(outcome.lapses);
    card.left = outcome.left;
    card.data = outcome.data;

    let revlog = RevLog {
        id: next_id(ctx.timing.now.saturating_mul(1_000)),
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

#[expect(
    clippy::cast_precision_loss,
    reason = "interval arithmetic only needs f32 precision"
)]
pub const fn as_f32(value: i32) -> f32 {
    value as f32
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "values are rounded and clamped before conversion"
)]
pub const fn as_i32(value: f32) -> i32 {
    value.clamp(I32_MIN_F32, I32_MAX_F32) as i32
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Anki stores memory state as f32"
)]
pub const fn f32_from_f64(value: f64) -> f32 {
    value as f32
}

/// Anki's fuzz seed for one card at one number of reps.
pub fn fuzz_seed(card_id: i64, reps: u32) -> u64 {
    u64::from_be_bytes(card_id.to_be_bytes()).wrapping_add(u64::from(reps))
}

pub fn as_u32(value: f32) -> u32 {
    u32::try_from(as_i32(value.round())).unwrap_or(0)
}

pub fn as_f32_u32(value: u32) -> f32 {
    as_f32(i32::try_from(value).unwrap_or(i32::MAX))
}

/// Anki's lower bound for a review interval, derived from its previous due day.
#[must_use]
pub fn minimum_review_fuzz_interval(
    interval: f32,
    previous_interval: u32,
    maximum_interval: u32,
) -> u32 {
    let maximum = maximum_interval.max(1);
    let upper =
        fuzz_bounds(interval.clamp(0.0, as_f32_u32(maximum)), 1, maximum).1;
    let rounded = as_u32(interval.round());
    if rounded > previous_interval {
        previous_interval.saturating_add(1).min(maximum)
    } else if previous_interval <= upper {
        previous_interval.min(maximum)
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

fn fuzz_bounds(interval: f32, minimum: u32, maximum: u32) -> (u32, u32) {
    let delta = fuzz_delta(interval);
    let lower = as_u32(interval - delta).clamp(minimum, maximum);
    let mut upper = as_u32(interval + delta).clamp(minimum, maximum);
    if upper == lower && upper > 2 && upper < maximum {
        upper = upper.saturating_add(1);
    }
    (lower, upper)
}

/// Applies Anki's review fuzz to a raw interval, using a deterministic factor.
#[must_use]
pub fn fuzz_interval(input: FuzzInput) -> i32 {
    let maximum = input.maximum.max(1);
    let minimum = input.minimum.min(maximum);
    let raw = input
        .interval
        .clamp(as_f32_u32(minimum), as_f32_u32(maximum));
    if !input.enabled {
        return i32::try_from(as_u32(raw.round()).clamp(minimum, maximum))
            .unwrap_or(i32::MAX);
    }
    let (lower, upper) = fuzz_bounds(raw, minimum, maximum);
    let seed = fuzz_seed(input.card_id, input.reps);
    // The factor is a pure function of the seed, so draw it per call. A
    // cache keyed by seed grows by one entry per answered review forever.
    let factor = StdRng::seed_from_u64(seed).random_range(0.0..1.0);
    let span = as_f32_u32(upper.saturating_sub(lower).saturating_add(1));
    let picked = (as_f32_u32(lower) + factor * span).floor();
    i32::try_from(as_u32(picked).clamp(minimum, maximum)).unwrap_or(i32::MAX)
}

/// The day range Anki's fuzz picks from, clamped to `minimum` and `maximum`.
#[must_use]
pub fn fuzz_window(interval: f32, minimum: u32, maximum: u32) -> (u32, u32) {
    let top = maximum.max(1);
    let bottom = minimum.min(top);
    fuzz_bounds(
        interval.clamp(as_f32_u32(bottom), as_f32_u32(top)),
        bottom,
        top,
    )
}

#[cfg(test)]
mod tests {
    use super::{fuzz_bounds, fuzz_delta, minimum_review_fuzz_interval};

    #[test]
    fn review_fuzz_bounds_match_anki() {
        assert_eq!(fuzz_delta(2.49), 0.0);
        assert_eq!(fuzz_bounds(2.49, 1, 1000), (2, 2));
        assert_eq!(fuzz_bounds(2.5, 1, 1000), (2, 4));
        assert_eq!(fuzz_bounds(7.0, 1, 1000), (5, 9));
        assert_eq!(fuzz_bounds(17.0, 1, 1000), (14, 20));
        assert_eq!(fuzz_bounds(37.0, 1, 1000), (33, 41));
    }

    #[test]
    fn previous_interval_limits_the_fuzz_range() {
        assert_eq!(minimum_review_fuzz_interval(2.726_948_3, 4, 36_500), 4);
        assert_eq!(minimum_review_fuzz_interval(2.726_948_3, 5, 36_500), 0);
        assert_eq!(minimum_review_fuzz_interval(4.591_988, 4, 36_500), 5);
    }
}
