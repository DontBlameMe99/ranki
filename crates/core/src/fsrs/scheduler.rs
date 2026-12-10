//! The FSRS scheduler: learning steps, review scheduling, and previews.

#![expect(
    clippy::too_many_arguments,
    clippy::excessive_nesting,
    reason = "Anki scheduling carries card, timing, rating and answer state"
)]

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
use ranki_model::Timing;
use ranki_model::next_id;

use crate::shared::FuzzInput;
use crate::shared::INITIAL_CARD_FACTOR;
use crate::shared::ReviewContext;
use crate::shared::ReviewOutcome;
use crate::shared::StepConfig;
use crate::shared::as_u32;
use crate::shared::finish;
use crate::shared::fuzz_interval;
use crate::shared::fuzz_seed;
use crate::shared::fuzzed_learning_delay;
use crate::shared::is_schedulable;
use crate::shared::learning_placement;
use crate::shared::minimum_review_fuzz_interval;
use crate::shared::review_kind;
use crate::shared::step_delay_seconds;
use crate::shared::step_outcome;
use crate::shared::step_position;
use crate::shared::unchanged;

use super::RATINGS;
use super::interval::clamp_desired_retention;
use super::load_balance::balanced_interval;
use super::memory::CardData;
use super::memory::MemoryWrite;
use super::memory::next_state_one;
use super::memory::next_states_upto;
use super::memory::write_decay;
use super::memory::zero_state;
use super::params::D_MIN;
use super::params::FsrsParams;
use super::params::S_MIN;

/// Anki's card ease after an answer.
///
/// A review card moves by Anki's deltas, while every other card keeps the ease
/// it had. Graduation into review sets the initial ease instead.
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
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "difficulty is clamped to a non-negative u32 range"
    )]
    let factor = scaled as u32;
    factor
}

/// Settings for the FSRS-5 scheduler.
#[derive(Clone, Debug, PartialEq)]
pub struct FsrsPreset {
    pub desired_retention: f32,
    pub maximum_interval: i32,
    pub learning_steps_seconds: Vec<u32>,
    pub relearning_steps_seconds: Vec<u32>,
    pub enable_fuzzing: bool,
    pub max_taken_secs: u32,
    /// Ease a card graduates into review with, in thousandths.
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

/// FSRS scheduler with model-driven memory state and deterministic fuzzing.
#[derive(Clone, Debug, PartialEq)]
pub struct FsrsScheduler {
    preset: FsrsPreset,
    params: FsrsParams,
    /// The filtered deck the card is being studied in, when it has one.
    preview: Option<FilteredDeck>,
    load_balance: Option<LoadBalance>,
}

struct Prepared {
    data: String,
    card_factor: u32,
    revlog_factor: u32,
    graduation: i32,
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

    /// Studies the card in a filtered deck.
    ///
    /// With rescheduling off, answers only decide when the card comes back
    /// inside the session, and the card returns home finished.
    #[must_use]
    pub fn with_preview(mut self, preview: Option<FilteredDeck>) -> Self {
        self.preview = preview;
        self
    }

    /// True when answers in this deck must not touch real scheduling.
    fn is_preview(&self) -> Option<&FilteredDeck> {
        self.preview.as_ref().filter(|deck| !deck.reschedule)
    }

    /// One answer in a preview deck.
    ///
    /// Again, Hard and Good come back after the delay the deck sets, and a
    /// zero delay or Easy sends the card home exactly as it arrived.
    fn preview_decision(
        &self,
        card: &Card,
        rating: Rating,
        timing: &Timing,
        deck: &FilteredDeck,
    ) -> ReviewDecision {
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
            if card.original_deck_id != 0 {
                answered.deck_id = card.original_deck_id;
            }
            answered.original_deck_id = 0;
            if card.original_due != 0 {
                answered.due = card.original_due;
            }
            answered.original_due = 0;
            if card.queue.is_due() {
                answered.queue =
                    restored_queue(answered.card_type, answered.due);
            }
        } else {
            answered.queue = CardQueue::Preview;
            // Anki fuzzes the deck's delay like any other learning step
            // before it stamps the due time.
            let fuzzed =
                fuzzed_learning_delay(fuzz_seed(card.id, card.reps), delay);
            answered.due = timing.now.saturating_add(i64::from(fuzzed));
        }
        // Anki reads the logged interval from the card's current state, and a
        // preview deck reports the deck's Again delay as that state.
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
            // Anki logs no ease factor for an answer that only previews.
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

    /// Applies a deck's imported learning and relearning steps.
    #[must_use]
    pub fn with_steps(mut self, steps: &DeckSteps) -> Self {
        self.preset
            .learning_steps_seconds
            .clone_from(&steps.learning);
        self.preset
            .relearning_steps_seconds
            .clone_from(&steps.relearning);
        self
    }

    /// Applies a deck's desired retention, clamped to Anki's valid range.
    #[must_use]
    pub const fn with_desired_retention(mut self, retention: f32) -> Self {
        self.preset.desired_retention = clamp_desired_retention(retention);
        self
    }

    /// Caps answer time at the deck preset's `maxTaken` seconds.
    #[must_use]
    pub const fn with_max_taken_secs(mut self, secs: u32) -> Self {
        self.preset.max_taken_secs = secs;
        self
    }

    /// Applies the deck preset's starting ease, in thousandths.
    #[must_use]
    pub const fn with_initial_ease(mut self, ease: u32) -> Self {
        self.preset.initial_ease = ease;
        self
    }

    /// Applies the deck preset's maximum review interval in days.
    #[must_use]
    pub const fn with_maximum_interval(mut self, days: i32) -> Self {
        self.preset.maximum_interval = if days > 1 { days } else { 1 };
        self
    }

    /// Spreads review intervals across the days given by Anki's load
    /// balancer. Without it, reviews get plain fuzz.
    #[must_use]
    pub fn with_load_balance(mut self, load: LoadBalance) -> Self {
        self.load_balance = Some(load);
        self
    }

    /// True for the cards Anki rounds before it fuzzes the new interval.
    ///
    /// Again keeps its own rule on every card type, unrounded and unfuzzed, so
    /// this only decides the other three buttons.
    const fn rounds_before_fuzz(ctx: &ReviewContext<'_>) -> bool {
        matches!(
            ctx.card.card_type,
            CardType::New | CardType::Learning | CardType::Relearning
        )
    }

    /// Anki's floor for a learning button.
    ///
    /// Hard and Good have none. Easy needs the fuzzed raw Good interval plus
    /// one, which is not the Good button itself.
    fn learning_minimum(
        &self,
        ctx: &ReviewContext<'_>,
        states: &[ItemState; 4],
        index: usize,
        maximum: u32,
    ) -> u32 {
        if index < 3 {
            return 1;
        }
        let good = states.get(2).map_or(0.0, |state| state.interval);
        let fuzzed = self.review_interval(ctx, good, 1, maximum, false);
        u32::try_from(fuzzed)
            .unwrap_or(0)
            .saturating_add(1)
            .min(maximum)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Anki's button minimum needs the card state and both bounds"
    )]
    fn interval_minimum(
        index: usize,
        raw: f32,
        previous: u32,
        maximum: u32,
        earlier_days: u32,
    ) -> u32 {
        let minimum = minimum_review_fuzz_interval(raw, previous, maximum);
        if index < 2 {
            minimum.max(1).min(maximum)
        } else {
            minimum.max(earlier_days).min(maximum)
        }
    }

    fn rating_count(rating: Rating) -> usize {
        usize::from(rating.code())
            .saturating_sub(1)
            .clamp(0, 3)
            .saturating_add(1)
    }

    /// The memory state the answered rating produces.
    fn answered_memory(states: &[ItemState; 4], rating: Rating) -> MemoryState {
        let index = Self::rating_count(rating).saturating_sub(1);
        states.get(index).map_or(
            MemoryState {
                stability: S_MIN,
                difficulty: D_MIN,
            },
            |state| state.memory,
        )
    }

    fn button_intervals(
        &self,
        ctx: &ReviewContext<'_>,
        states: &[ItemState; 4],
        needed: usize,
    ) -> [i32; 4] {
        let maximum = u32::try_from(self.preset.maximum_interval.max(1))
            .unwrap_or(u32::MAX);
        let previous =
            u32::try_from(ctx.card.interval.max(0)).unwrap_or(u32::MAX);
        let learning = Self::rounds_before_fuzz(ctx);
        let mut intervals = [0_i32; 4];
        let mut previous_interval = 0_i32;
        // A learning card's buttons do not depend on each other (the fuzz
        // factor is seeded per card), so reviews need only their own slot.
        // Previews ask for all four and keep the full loop.
        let (start, count) = if learning && needed < 4 {
            (needed.saturating_sub(1), 1)
        } else {
            (0, needed)
        };
        for (index, slot) in
            intervals.iter_mut().enumerate().skip(start).take(count)
        {
            let raw = states.get(index).map_or(0.0, |state| state.interval);
            let earlier = u32::try_from(previous_interval)
                .unwrap_or(maximum)
                .saturating_add(1)
                .min(maximum);
            let minimum = if learning {
                self.learning_minimum(ctx, states, index, maximum)
            } else {
                Self::interval_minimum(index, raw, previous, maximum, earlier)
            };
            if index == 0 {
                // Anki takes Again from the raw interval with no fuzz or
                // previous-interval floor, then caps it below the maximum.
                let cap = maximum.saturating_sub(1).max(1);
                let rounded = as_u32(raw.round()).clamp(1, cap);
                *slot = i32::try_from(rounded).unwrap_or(i32::MAX);
            } else {
                *slot =
                    self.review_interval(ctx, raw, minimum, maximum, learning);
            }
            previous_interval = *slot;
        }
        intervals
    }

    /// The day a review interval lands on: load balanced where the preset
    /// allows it, otherwise plain fuzz.
    fn review_interval(
        &self,
        ctx: &ReviewContext<'_>,
        raw: f32,
        minimum: u32,
        maximum: u32,
        round_first: bool,
    ) -> i32 {
        // Anki rounds a learning interval before it fuzzes it, and fuzzes a
        // review interval as the raw model value.
        let interval = if round_first {
            raw.round().max(1.0)
        } else {
            raw
        };
        let seed = fuzz_seed(ctx.card.id, ctx.card.reps);
        if self.preset.enable_fuzzing
            && let Some(load) = self.load_balance.as_ref()
            && let Some(days) =
                balanced_interval(load, seed, interval, minimum, maximum)
        {
            return i32::try_from(days).unwrap_or(i32::MAX);
        }
        fuzz_interval(FuzzInput {
            interval,
            minimum,
            maximum,
            card_id: ctx.card.id,
            reps: ctx.card.reps,
            enabled: self.preset.enable_fuzzing,
        })
    }

    /// The rating states grading needs. A learning card's buttons do not
    /// depend on each other, so only the answered slot is computed, plus
    /// the Good slot the Easy minimum reads. A review card's buttons
    /// chain, so the ratings up to the answered one are computed.
    fn states_for(
        &self,
        ctx: &ReviewContext<'_>,
        memory: Option<MemoryState>,
        elapsed: u32,
        needed: usize,
    ) -> [ItemState; 4] {
        if Self::rounds_before_fuzz(ctx) {
            let retention = self.preset.desired_retention;
            let mut states =
                [zero_state(), zero_state(), zero_state(), zero_state()];
            let answered_index = needed.saturating_sub(1);
            if let Some(slot) = states.get_mut(answered_index) {
                *slot = next_state_one(
                    &self.params,
                    memory,
                    retention,
                    elapsed,
                    answered_index,
                );
            }
            if answered_index == 3
                && let Some(slot) = states.get_mut(2)
            {
                *slot =
                    next_state_one(&self.params, memory, retention, elapsed, 2);
            }
            states
        } else {
            next_states_upto(
                &self.params,
                memory,
                self.preset.desired_retention,
                elapsed,
                needed,
            )
        }
    }

    fn prepare(
        &self,
        ctx: &ReviewContext<'_>,
        card_data: &CardData<'_>,
    ) -> Prepared {
        let needed = Self::rating_count(ctx.rating);
        let elapsed =
            card_data.elapsed_days(ctx.card, ctx.last_review_secs, ctx.timing);
        let memory = card_data.memory;
        let states = self.states_for(ctx, memory, elapsed, needed);
        let intervals = self.button_intervals(ctx, &states, needed);
        let answered = Self::answered_memory(&states, ctx.rating);
        Prepared {
            data: card_data.render(
                answered,
                MemoryWrite {
                    desired_retention: clamp_desired_retention(
                        self.preset.desired_retention,
                    ),
                    decay: self.params.decay(),
                    now_secs: ctx.timing.now,
                },
            ),
            card_factor: review_factor(ctx),
            revlog_factor: difficulty_factor(answered.difficulty),
            graduation: intervals
                .get(needed.saturating_sub(1))
                .copied()
                .unwrap_or(1)
                .max(1),
        }
    }

    fn plan(&self, ctx: &ReviewContext<'_>) -> ReviewOutcome {
        // Unschedulable cards are rejected by the public API before planning.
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
        let relearning = ctx.card.card_type == CardType::Relearning;
        let steps = if relearning {
            &self.preset.relearning_steps_seconds
        } else {
            &self.preset.learning_steps_seconds
        };
        step_outcome(
            ctx,
            StepConfig {
                steps,
                relearning,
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
                    relearning: true,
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
            due: ctx.timing.due_from_days(prepared.graduation),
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
        rating: Rating,
        timing: &Timing,
        last_review_secs: Option<i64>,
        answer_ms: u32,
    ) -> ReviewContext<'card> {
        ReviewContext {
            card,
            rating,
            timing: *timing,
            last_review_secs,
            answer_ms: answer_ms
                .min(self.preset.max_taken_secs.saturating_mul(1_000)),
        }
    }

    /// Convenience wrapper for callers without collection timing metadata.
    #[must_use]
    pub fn schedule(
        &self,
        card: &Card,
        rating: Rating,
        now_secs: i64,
        collection_start_secs: i64,
    ) -> ReviewDecision {
        let timing = Timing::v1(now_secs, collection_start_secs);
        let ctx = self.context(card, rating, &timing, None, 0);
        self.schedule_timed(card, rating, &timing, None, 0)
            .unwrap_or_else(|| unchanged(&ctx))
    }

    /// Recomputes a review card due from its last review under current
    /// weights and retention.
    ///
    /// The stored memory state stays as the last answer left it. Only the
    /// interval from its stability, the due day from the last review day,
    /// and the recorded retention and decay change. Returns `None` when
    /// the card is not a review card with memory state, sits in a filtered
    /// deck, or the recomputed schedule matches the stored one.
    #[must_use]
    pub fn reschedule_timed(
        &self,
        card: &Card,
        timing: &Timing,
        last_review_secs: Option<i64>,
    ) -> Option<ReviewDecision> {
        if card.card_type != CardType::Review || self.preview.is_some() {
            return None;
        }
        let card_data = CardData::parse(&card.data);
        let state = card_data.memory?;
        if card_data.matches_preset(
            self.preset.desired_retention,
            self.params.decay(),
        ) {
            return None;
        }
        let last_secs = last_review_secs
            .or_else(|| card_data.stored_last_review_secs())
            .unwrap_or(card.modified);
        let elapsed = card_data.elapsed_days(card, Some(last_secs), *timing);
        let last_day =
            i64::from(timing.days_elapsed).saturating_sub(i64::from(elapsed));
        let maximum = u32::try_from(self.preset.maximum_interval.max(1))
            .unwrap_or(u32::MAX);
        let raw = super::interval::raw_interval_days_for_stability(
            state.stability,
            self.preset.desired_retention,
            self.params.decay(),
        );
        let previous = u32::try_from(card.interval.max(0)).unwrap_or(u32::MAX);
        let minimum = minimum_review_fuzz_interval(raw, previous, maximum);
        let ctx = self.context(card, Rating::Good, timing, Some(last_secs), 0);
        let interval = self.review_interval(&ctx, raw, minimum, maximum, false);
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

    /// Schedules `card` after `rating`, or returns `None` for a card that
    /// cannot be answered. Answer time is capped by the effective preset.
    #[must_use]
    pub fn schedule_timed(
        &self,
        card: &Card,
        rating: Rating,
        timing: &Timing,
        last_review_secs: Option<i64>,
        answer_ms: u32,
    ) -> Option<ReviewDecision> {
        if !is_schedulable(card) {
            return None;
        }
        if let Some(deck) = self.is_preview() {
            return Some(self.preview_decision(card, rating, timing, deck));
        }
        let ctx =
            self.context(card, rating, timing, last_review_secs, answer_ms);
        let mut decision = finish(&ctx, self.plan(&ctx));
        if self.preview.is_some() {
            settle_filtered_card(&mut decision);
        }
        Some(decision)
    }

    /// Returns the four rating intervals from one shared memory pass.
    #[must_use]
    pub fn preview_all_timed(
        &self,
        card: &Card,
        timing: &Timing,
        last_review_secs: Option<i64>,
    ) -> [i32; 4] {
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
        let elapsed = card_data.elapsed_days(card, last_review_secs, *timing);
        let ctx =
            self.context(card, Rating::Again, timing, last_review_secs, 0);
        let states = next_states_upto(
            &self.params,
            card_data.memory,
            self.preset.desired_retention,
            elapsed,
            RATINGS.len(),
        );
        let intervals = self.button_intervals(&ctx, &states, RATINGS.len());
        let mut previews = [0_i32; 4];
        for ((preview, rating), interval) in
            previews.iter_mut().zip(RATINGS).zip(intervals)
        {
            let ctx = self.context(card, rating, timing, last_review_secs, 0);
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

/// Keeps a card in its filtered deck until it graduates, then sends it home.
///
/// Anki mirrors the card's due into odue while it stays, and clears both od
/// fields when the answer leaves the card in a review state.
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

/// The delay a preview rating shows on its button, as negative seconds.
fn preview_seconds(deck: &FilteredDeck, rating: Rating) -> i32 {
    let delay = match rating {
        Rating::Again => deck.preview_again_secs,
        Rating::Hard => deck.preview_hard_secs,
        Rating::Good => deck.preview_good_secs,
        Rating::Easy => 0,
    };
    i32::try_from(delay).unwrap_or(i32::MAX).wrapping_neg()
}

/// The queue a card returns to, derived from its type and restored due.
const fn restored_queue(card_type: CardType, due: i64) -> CardQueue {
    match card_type {
        CardType::New => CardQueue::New,
        CardType::Review => CardQueue::Review,
        CardType::Learning | CardType::Relearning => {
            if due > 1_000_000_000 {
                CardQueue::Learning
            } else {
                CardQueue::DayLearning
            }
        }
    }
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
