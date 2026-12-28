use fsrs::ItemState;
use fsrs::MemoryState;
use ranki_model::Card;
use ranki_model::CardQueue;
use ranki_model::CardType;
use ranki_model::DeckSteps;
use ranki_model::FilteredDeck;
use ranki_model::LoadBalance;
use ranki_model::Rating;
use ranki_model::RevLog;
use ranki_model::RevLogKind;
use ranki_model::ReviewDecision;
use ranki_model::next_id;

use crate::shared::FuzzInput;
use crate::shared::INITIAL_CARD_FACTOR;
use crate::shared::IntervalBounds;
use crate::shared::RatingSlot;
use crate::shared::ReviewAnswer;
use crate::shared::ReviewContext;
use crate::shared::ReviewOutcome;
use crate::shared::ReviewTime;
use crate::shared::StepConfig;
use crate::shared::StepMode;
use crate::shared::finish;
use crate::shared::fuzz_interval;
use crate::shared::fuzz_seed;
use crate::shared::fuzzed_learning_delay;
use crate::shared::is_schedulable;
use crate::shared::learning_placement;
use crate::shared::minimum_review_fuzz_interval;
use crate::shared::review_kind;
use crate::shared::rounded_u32;
use crate::shared::step_delay_seconds;
use crate::shared::step_outcome;
use crate::shared::step_position;
use crate::shared::unchanged;
use ranki_model::num::u32_from_f32_saturating;

use super::RATINGS;
use super::interval::IntervalPolicy;
use super::interval::clamp_desired_retention;
use super::load_balance::DayBalancer;
use super::memory::CardData;
use super::memory::MemoryWrite;
use super::memory::ReviewHistory;
use super::memory::ReviewModel;
use super::memory::write_decay;
use super::memory::zero_state;
use super::params::D_MIN;
use super::params::FsrsParams;
use super::params::S_MIN;

fn review_factor(ctx: &ReviewContext<'_>) -> u32 {
    if ctx.card.card_type != CardType::Review {
        return ctx.card.factor;
    }
    let delta = match ctx.rating {
        Rating::Again => -200_i32,
        Rating::Hard => -150,
        Rating::Good => 0,
        Rating::Easy => 150,
    };
    let factor = i64::from(ctx.card.factor)
        .saturating_add(i64::from(delta))
        .max(1_300);
    u32::try_from(factor).unwrap_or(u32::MAX)
}

fn difficulty_factor(difficulty: f32) -> u32 {
    if !difficulty.is_finite() || difficulty <= 0.0 {
        return 0;
    }
    let shifted = ((difficulty - 1.0) / 9.0 + 0.1) * 1_000.0;
    let scaled = shifted.round().min(4_294_967_295.0);
    u32_from_f32_saturating(scaled)
}

#[derive(Clone, Debug, PartialEq)]
pub struct FsrsPreset {
    pub desired_retention: f32,
    pub maximum_interval: i32,
    pub learning_steps_seconds: Vec<u32>,
    pub relearning_steps_seconds: Vec<u32>,
    pub enable_fuzzing: bool,
    pub max_taken_secs: u32,
    /// In thousandths.
    pub initial_ease: u32,
}

impl Default for FsrsPreset {
    fn default() -> Self {
        Self {
            desired_retention: 0.9,
            maximum_interval: 36_500,
            learning_steps_seconds: vec![60, 600],
            relearning_steps_seconds: vec![600],
            enable_fuzzing: true,
            max_taken_secs: 60,
            initial_ease: INITIAL_CARD_FACTOR,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FsrsScheduler {
    preset: FsrsPreset,
    params: FsrsParams,
    preview: Option<FilteredDeck>,
    load_balance: Option<LoadBalance>,
}

#[derive(Clone, Copy)]
enum IntervalRounding {
    Raw,
    RoundFirst,
}

#[derive(Clone, Copy)]
struct IntervalRequest {
    raw: f32,
    bounds: IntervalBounds,
    rounding: IntervalRounding,
}

struct ReviewStates {
    states: [ItemState; 4],
    needed: usize,
}

impl ReviewStates {
    fn answered_memory(&self, rating: Rating) -> MemoryState {
        let slot = RatingSlot::from_rating(rating);
        self.states.get(slot.index()).map_or(
            MemoryState {
                stability: S_MIN,
                difficulty: D_MIN,
            },
            |state| state.memory,
        )
    }
}

struct Prepared {
    data: String,
    card_factor: u32,
    revlog_factor: u32,
    graduation: i32,
}

struct ButtonIntervalContext<'a, 'card> {
    scheduler: &'a FsrsScheduler,
    ctx: &'a ReviewContext<'card>,
    review: &'a ReviewStates,
    maximum: u32,
    previous: u32,
    learning: bool,
}

impl ButtonIntervalContext<'_, '_> {
    fn interval(&self, index: usize, previous_interval: i32) -> i32 {
        let raw = self
            .review
            .states
            .get(index)
            .map_or(0.0, |state| state.interval);
        if index == 0 {
            let cap = self.maximum.saturating_sub(1).max(1);
            let rounded = rounded_u32(raw.round()).clamp(1, cap);
            return i32::try_from(rounded).unwrap_or(i32::MAX);
        }
        let earlier = u32::try_from(previous_interval)
            .unwrap_or(self.maximum)
            .saturating_add(1)
            .min(self.maximum);
        let minimum = self.minimum(index, earlier);
        let rounding = if self.learning {
            IntervalRounding::RoundFirst
        } else {
            IntervalRounding::Raw
        };
        self.scheduler.review_interval(
            self.ctx,
            IntervalRequest {
                raw,
                bounds: IntervalBounds::new(minimum, self.maximum),
                rounding,
            },
        )
    }

    fn minimum(&self, index: usize, earlier: u32) -> u32 {
        if self.learning {
            return self.scheduler.learning_minimum(self.ctx, self.review);
        }
        let raw = self
            .review
            .states
            .get(index)
            .map_or(0.0, |state| state.interval);
        let minimum =
            minimum_review_fuzz_interval(raw, self.previous, self.maximum);
        if index < 2 {
            minimum.max(1).min(self.maximum)
        } else {
            minimum.max(earlier).min(self.maximum)
        }
    }
}

impl FsrsScheduler {
    #[must_use]
    pub fn new(preset: FsrsPreset) -> Self {
        let clamped = FsrsPreset {
            desired_retention: clamp_desired_retention(
                preset.desired_retention,
            ),
            ..preset
        };
        Self {
            preset: clamped,
            params: FsrsParams::default(),
            preview: None,
            load_balance: None,
        }
    }

    #[must_use]
    pub fn with_preview(mut self, preview: Option<FilteredDeck>) -> Self {
        self.preview = preview;
        self
    }

    fn is_preview(&self) -> Option<&FilteredDeck> {
        self.preview.as_ref().filter(|deck| !deck.reschedule)
    }

    fn preview_decision(
        &self,
        ctx: &ReviewContext<'_>,
        deck: &FilteredDeck,
    ) -> ReviewDecision {
        let timing = ctx.timing();
        let card = ctx.card;
        let rating = ctx.rating;
        let delay = match rating {
            Rating::Again => deck.preview_again_secs,
            Rating::Hard => deck.preview_hard_secs,
            Rating::Good => deck.preview_good_secs,
            Rating::Easy => 0,
        };
        let finished = delay == 0 || rating == Rating::Easy;
        let mut answered = card.clone();
        answered.modified = timing.now;
        answered.usn = -1;
        answered.data = write_decay(&card.data, self.params.decay());
        if finished {
            finish_preview_card(&mut answered, card);
        } else {
            answered.queue = CardQueue::Preview;
            let fuzzed =
                fuzzed_learning_delay(fuzz_seed(card.id, card.reps), delay);
            answered.due = timing.now.saturating_add(i64::from(fuzzed));
        }
        let last_interval = i32::try_from(deck.preview_again_secs)
            .unwrap_or_default()
            .saturating_neg();
        let interval = if finished {
            0
        } else {
            i32::try_from(delay).unwrap_or_default().saturating_neg()
        };
        let revlog = RevLog {
            id: next_id(timing.now.saturating_mul(1_000)),
            card_id: card.id,
            usn: -1,
            ease: rating.code(),
            interval,
            last_interval,
            factor: 0,
            time_ms: 0,
            kind: RevLogKind::Filtered,
        };
        ReviewDecision {
            card: answered,
            revlog,
            expected_modified: card.modified,
            expected_usn: card.usn,
        }
    }

    #[must_use]
    pub const fn with_params(mut self, params: FsrsParams) -> Self {
        self.params = params;
        self
    }

    #[must_use]
    pub fn with_steps(mut self, steps: DeckSteps) -> Self {
        self.preset.learning_steps_seconds = steps.learning;
        self.preset.relearning_steps_seconds = steps.relearning;
        self
    }

    #[must_use]
    pub const fn with_desired_retention(mut self, retention: f32) -> Self {
        self.preset.desired_retention = clamp_desired_retention(retention);
        self
    }

    #[must_use]
    pub const fn with_max_taken_secs(mut self, secs: u32) -> Self {
        self.preset.max_taken_secs = secs;
        self
    }

    #[must_use]
    pub const fn with_initial_ease(mut self, ease: u32) -> Self {
        self.preset.initial_ease = ease;
        self
    }

    #[must_use]
    pub const fn with_maximum_interval(mut self, days: i32) -> Self {
        self.preset.maximum_interval = if days > 1 { days } else { 1 };
        self
    }

    #[must_use]
    pub fn with_load_balance(mut self, load: LoadBalance) -> Self {
        self.load_balance = Some(load);
        self
    }

    fn maximum_days(&self) -> u32 {
        u32::try_from(self.preset.maximum_interval.max(1)).unwrap_or(u32::MAX)
    }

    fn interval_policy(&self) -> IntervalPolicy {
        IntervalPolicy::new(
            self.preset.desired_retention,
            self.params.decay(),
            self.preset.maximum_interval,
        )
    }

    const fn review_model(&self) -> ReviewModel<'_> {
        ReviewModel::new(&self.params, self.preset.desired_retention)
    }

    const fn rounds_before_fuzz(ctx: &ReviewContext<'_>) -> bool {
        matches!(
            ctx.card.card_type,
            CardType::New | CardType::Learning | CardType::Relearning
        )
    }

    fn learning_minimum(
        &self,
        ctx: &ReviewContext<'_>,
        review: &ReviewStates,
    ) -> u32 {
        if RatingSlot::from_rating(ctx.rating) != RatingSlot::EASY {
            return 1;
        }
        let maximum = self.maximum_days();
        let good = review
            .states
            .get(RatingSlot::GOOD.index())
            .map_or(0.0, |state| state.interval);
        let fuzzed = self.review_interval(
            ctx,
            IntervalRequest {
                raw: good,
                bounds: IntervalBounds::new(1, maximum),
                rounding: IntervalRounding::Raw,
            },
        );
        u32::try_from(fuzzed)
            .unwrap_or(0)
            .saturating_add(1)
            .min(maximum)
    }

    fn button_intervals(
        &self,
        ctx: &ReviewContext<'_>,
        review: &ReviewStates,
    ) -> [i32; 4] {
        let maximum = self.maximum_days();
        let previous =
            u32::try_from(ctx.card.interval.max(0)).unwrap_or(u32::MAX);
        let learning = Self::rounds_before_fuzz(ctx);
        let job = ButtonIntervalContext {
            scheduler: self,
            ctx,
            review,
            maximum,
            previous,
            learning,
        };
        let mut intervals = [0_i32; 4];
        let mut previous_interval = 0_i32;
        let (start, count) = if learning && review.needed < 4 {
            (review.needed.saturating_sub(1), 1)
        } else {
            (0, review.needed)
        };
        for (index, slot) in
            intervals.iter_mut().enumerate().skip(start).take(count)
        {
            *slot = job.interval(index, previous_interval);
            previous_interval = *slot;
        }
        intervals
    }

    fn review_interval(
        &self,
        ctx: &ReviewContext<'_>,
        request: IntervalRequest,
    ) -> i32 {
        let interval = match request.rounding {
            IntervalRounding::Raw => request.raw,
            IntervalRounding::RoundFirst => request.raw.round().max(1.0),
        };
        let seed = fuzz_seed(ctx.card.id, ctx.card.reps);
        if self.preset.enable_fuzzing
            && let Some(load) = self.load_balance.as_ref()
            && let Some(days) = DayBalancer::new(load, seed)
                .balanced_interval(interval, request.bounds)
        {
            return i32::try_from(days).unwrap_or(i32::MAX);
        }
        fuzz_interval(FuzzInput {
            interval,
            bounds: request.bounds,
            card_id: ctx.card.id,
            reps: ctx.card.reps,
            enabled: self.preset.enable_fuzzing,
        })
    }

    fn states_for(
        &self,
        ctx: &ReviewContext<'_>,
        card_data: &CardData<'_>,
    ) -> ReviewStates {
        let needed = RatingSlot::from_rating(ctx.rating)
            .index()
            .saturating_add(1);
        let history = ReviewHistory::new(
            card_data.memory,
            card_data.elapsed_days(ctx.card, ctx.time),
        );
        let model = self.review_model();
        if !Self::rounds_before_fuzz(ctx) {
            return ReviewStates {
                states: model.next_states(history, needed),
                needed,
            };
        }
        let mut states =
            [zero_state(), zero_state(), zero_state(), zero_state()];
        let answered = RatingSlot::from_rating(ctx.rating);
        if let Some(slot) = states.get_mut(answered.index()) {
            *slot = model.next_state(history, answered);
        }
        if answered == RatingSlot::EASY
            && let Some(slot) = states.get_mut(RatingSlot::GOOD.index())
        {
            *slot = model.next_state(history, RatingSlot::GOOD);
        }
        ReviewStates { states, needed }
    }

    fn prepare(
        &self,
        ctx: &ReviewContext<'_>,
        card_data: &CardData<'_>,
    ) -> Prepared {
        let review = self.states_for(ctx, card_data);
        let intervals = self.button_intervals(ctx, &review);
        let answered = review.answered_memory(ctx.rating);
        Prepared {
            data: card_data.render(
                answered,
                MemoryWrite {
                    desired_retention: clamp_desired_retention(
                        self.preset.desired_retention,
                    ),
                    decay: self.params.decay(),
                    now_secs: ctx.timing().now,
                },
            ),
            card_factor: review_factor(ctx),
            revlog_factor: difficulty_factor(answered.difficulty),
            graduation: intervals
                .get(review.needed.saturating_sub(1))
                .copied()
                .unwrap_or(1)
                .max(1),
        }
    }

    fn plan(&self, ctx: &ReviewContext<'_>) -> ReviewOutcome {
        let card_data = CardData::parse(&ctx.card.data)
            .with_original_position(ctx.card, self.preview.is_some());
        let prepared = self.prepare(ctx, &card_data);
        match ctx.card.card_type {
            CardType::New | CardType::Learning | CardType::Relearning => {
                self.schedule_steps(ctx, prepared)
            }
            CardType::Review => self.schedule_review(ctx, prepared),
        }
    }

    fn schedule_steps(
        &self,
        ctx: &ReviewContext<'_>,
        prepared: Prepared,
    ) -> ReviewOutcome {
        let mode = if ctx.card.card_type == CardType::Relearning {
            StepMode::Relearning
        } else {
            StepMode::Learning
        };
        let steps = if mode.is_relearning() {
            &self.preset.relearning_steps_seconds
        } else {
            &self.preset.learning_steps_seconds
        };
        step_outcome(
            ctx,
            StepConfig {
                steps,
                mode,
                graduation_interval: prepared.graduation,
                initial_ease: self.preset.initial_ease,
                card_factor: prepared.card_factor,
                revlog_factor: prepared.revlog_factor,
                data: prepared.data,
            },
        )
    }

    fn schedule_review(
        &self,
        ctx: &ReviewContext<'_>,
        prepared: Prepared,
    ) -> ReviewOutcome {
        let steps = &self.preset.relearning_steps_seconds;
        if ctx.rating == Rating::Again && !steps.is_empty() {
            let mut outcome = step_outcome(
                ctx,
                StepConfig {
                    steps,
                    mode: StepMode::Relearning,
                    graduation_interval: prepared.graduation,
                    initial_ease: self.preset.initial_ease,
                    card_factor: prepared.card_factor,
                    revlog_factor: prepared.revlog_factor,
                    data: prepared.data,
                },
            );
            outcome.lapses = 1;
            return outcome;
        }
        let last_interval = ctx.card.interval.max(0);
        ReviewOutcome {
            card_type: CardType::Review,
            queue: CardQueue::Review,
            due: ctx.timing().due_from_days(prepared.graduation),
            card_interval: prepared.graduation,
            interval: prepared.graduation,
            lapses: u32::from(ctx.rating == Rating::Again),
            left: 0,
            card_factor: prepared.card_factor,
            revlog_factor: prepared.revlog_factor,
            data: prepared.data,
            kind: review_kind(ctx),
            last_interval,
        }
    }
}

impl Default for FsrsScheduler {
    fn default() -> Self {
        Self::new(FsrsPreset::default())
    }
}

impl FsrsScheduler {
    fn context<'card>(
        &self,
        card: &'card Card,
        answer: ReviewAnswer,
    ) -> ReviewContext<'card> {
        let answer_ms = answer
            .answer_ms
            .min(self.preset.max_taken_secs.saturating_mul(1_000));
        ReviewContext::from_answer(card, answer.with_answer_ms(answer_ms))
    }

    #[must_use]
    pub fn schedule(
        &self,
        card: &Card,
        answer: ReviewAnswer,
    ) -> ReviewDecision {
        self.schedule_timed(card, answer).unwrap_or_else(|| {
            let ctx = self.context(card, answer);
            unchanged(&ctx)
        })
    }

    #[must_use]
    pub fn reschedule_timed(
        &self,
        card: &Card,
        time: ReviewTime,
    ) -> Option<ReviewDecision> {
        if card.card_type != CardType::Review || self.preview.is_some() {
            return None;
        }
        let timing = time.timing;
        let card_data = CardData::parse(&card.data);
        let state = card_data.memory?;
        if card_data
            .matches_preset(self.preset.desired_retention, self.params.decay())
        {
            return None;
        }
        let last_secs = time
            .last_review_secs
            .or_else(|| card_data.stored_last_review_secs())
            .unwrap_or(card.modified);
        let elapsed = card_data
            .elapsed_days(card, ReviewTime::new(timing, Some(last_secs)));
        let last_day =
            i64::from(timing.days_elapsed).saturating_sub(i64::from(elapsed));
        let maximum = self.maximum_days();
        let raw = self.interval_policy().raw_days(state.stability);
        let previous = u32::try_from(card.interval.max(0)).unwrap_or(u32::MAX);
        let minimum =
            minimum_review_fuzz_interval(raw, previous, maximum).max(1);
        let answer = ReviewAnswer::new(
            Rating::Good,
            ReviewTime::new(timing, Some(last_secs)),
        );
        let ctx = self.context(card, answer);
        let interval = self.review_interval(
            &ctx,
            IntervalRequest {
                raw,
                bounds: IntervalBounds::new(minimum, maximum),
                rounding: IntervalRounding::Raw,
            },
        );
        let due = last_day.saturating_add(i64::from(interval));
        if due == card.due && interval == card.interval {
            return None;
        }
        let mut rescheduled = card.clone();
        rescheduled.modified = timing.now;
        rescheduled.usn = -1;
        rescheduled.due = due;
        rescheduled.interval = interval;
        rescheduled.data = card_data.render(
            state,
            MemoryWrite {
                desired_retention: self.preset.desired_retention,
                decay: self.params.decay(),
                now_secs: last_secs,
            },
        );
        let revlog = RevLog {
            id: next_id(timing.now.saturating_mul(1_000)),
            card_id: card.id,
            usn: -1,
            ease: 0,
            interval,
            last_interval: card.interval.max(0),
            factor: 0,
            time_ms: 0,
            kind: RevLogKind::Rescheduled,
        };
        Some(ReviewDecision {
            card: rescheduled,
            revlog,
            expected_modified: card.modified,
            expected_usn: card.usn,
        })
    }

    #[must_use]
    pub fn schedule_timed(
        &self,
        card: &Card,
        answer: ReviewAnswer,
    ) -> Option<ReviewDecision> {
        if !is_schedulable(card) {
            return None;
        }
        if let Some(deck) = self.is_preview() {
            let ctx = self.context(card, answer);
            return Some(self.preview_decision(&ctx, deck));
        }
        let ctx = self.context(card, answer);
        let mut decision = finish(&ctx, self.plan(&ctx));
        if self.preview.is_some() {
            settle_filtered_card(&mut decision);
        }
        Some(decision)
    }

    #[must_use]
    pub fn preview_all_timed(&self, card: &Card, time: ReviewTime) -> [i32; 4] {
        if !is_schedulable(card) {
            return [card.interval; 4];
        }
        if let Some(deck) = self.is_preview() {
            return [
                preview_seconds(deck, Rating::Again),
                preview_seconds(deck, Rating::Hard),
                preview_seconds(deck, Rating::Good),
                preview_seconds(deck, Rating::Easy),
            ];
        }
        let card_data = CardData::parse(&card.data);
        let elapsed = card_data.elapsed_days(card, time);
        let ctx = self.context(card, ReviewAnswer::new(Rating::Again, time));
        let history = ReviewHistory::new(card_data.memory, elapsed);
        let states = self.review_model().next_states(history, RATINGS.len());
        let intervals = self.button_intervals(
            &ctx,
            &ReviewStates {
                states,
                needed: RATINGS.len(),
            },
        );
        let mut previews = [0_i32; 4];
        for ((preview, rating), interval) in
            previews.iter_mut().zip(RATINGS).zip(intervals)
        {
            let ctx = self.context(card, ReviewAnswer::new(rating, time));
            let graduation = interval.max(1);
            *preview = self.preview_interval_for(&ctx, graduation);
        }
        previews
    }

    fn preview_interval_for(
        &self,
        ctx: &ReviewContext<'_>,
        graduation: i32,
    ) -> i32 {
        if ctx.card.card_type == CardType::Review
            && (ctx.rating != Rating::Again
                || self.preset.relearning_steps_seconds.is_empty())
        {
            return graduation;
        }
        let steps = if ctx.card.card_type == CardType::Review
            || ctx.card.card_type == CardType::Relearning
        {
            &self.preset.relearning_steps_seconds
        } else {
            &self.preset.learning_steps_seconds
        };
        step_preview_interval(ctx, steps, graduation)
    }
}

const fn finish_preview_card(answered: &mut Card, source: &Card) {
    if source.original_deck_id != 0 {
        answered.deck_id = source.original_deck_id;
    }
    answered.original_deck_id = 0;
    if source.original_due != 0 {
        answered.due = source.original_due;
    }
    answered.original_due = 0;
    if source.queue.is_due() {
        answered.queue =
            ranki_model::restored_queue(answered.card_type, answered.due);
    }
}

fn settle_filtered_card(decision: &mut ReviewDecision) {
    if decision.card.original_deck_id == 0 {
        return;
    }
    if decision.card.card_type == CardType::Review {
        decision.card.deck_id = decision.card.original_deck_id;
        decision.card.original_deck_id = 0;
        decision.card.original_due = 0;
    } else {
        decision.card.original_due = decision.card.due;
    }
}

fn preview_seconds(deck: &FilteredDeck, rating: Rating) -> i32 {
    let delay = match rating {
        Rating::Again => deck.preview_again_secs,
        Rating::Hard => deck.preview_hard_secs,
        Rating::Good => deck.preview_good_secs,
        Rating::Easy => 0,
    };
    i32::try_from(delay).unwrap_or(i32::MAX).wrapping_neg()
}

fn step_preview_interval(
    ctx: &ReviewContext<'_>,
    steps: &[u32],
    graduation: i32,
) -> i32 {
    let total = steps.len();
    let remaining = if ctx.card.card_type == CardType::New {
        total
    } else {
        step_position(ctx.card.left, total)
    };
    step_delay_seconds(steps, remaining, ctx.rating)
        .map_or(graduation, |seconds| learning_placement(ctx, seconds, 0).2)
}
