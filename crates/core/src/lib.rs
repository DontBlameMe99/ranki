//! Anki-compatible FSRS scheduling for cards.
//! Step delays use Unix seconds, while review intervals use day numbers.

mod fsrs;
mod optimizer;
pub mod plan;
pub(crate) mod shared;

#[cfg(test)]
mod tests;

pub use fsrs::{
    ANKI_DEFAULT_PARAMS, CardMemory, DEFAULT_DECAY, FsrsParams, FsrsPreset,
    FsrsScheduler, MAX_DESIRED_RETENTION, MIN_DESIRED_RETENTION, card_memories,
    card_relative_retrievability, card_retrievability, card_stability,
    clamp_desired_retention, estimated_reviews, retrievability,
};
pub use optimizer::{
    AUTO_OPTIMIZE_MIN_REVIEWS, MIN_TRAINING_ITEMS, OptimizationInput,
    OptimizationReport, OptimizationTrigger, ReviewRecord, day_gate, optimize,
    should_auto_optimize,
};

use ranki_model::{Card, Settings, Store, Timing};

/// Builds the FSRS scheduler from resolved settings.
///
/// Anki defaults apply unless the settings provide parameters, decay, or a
/// desired retention.
#[must_use]
pub fn from_settings(settings: &Settings) -> FsrsScheduler {
    let params = FsrsParams::from_slice(&settings.fsrs_params)
        .unwrap_or_default()
        .with_decay(settings.fsrs_decay);
    FsrsScheduler::new(FsrsPreset {
        desired_retention: settings.desired_retention,
        ..FsrsPreset::default()
    })
    .with_params(params)
}

/// Applies the card's deck preset to a scheduler.
///
/// Anki's preset weights win over local config weights, because the collection
/// is shared with Anki. A preset without weights keeps the scheduler's own, so
/// auto-optimized config weights still apply. Filtered cards use their home
/// deck's preset, and a store without preset metadata keeps the given model.
/// The card is also spread across the days near its interval.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the card's scheduler needs the store and the collection's day"
)]
pub fn scheduler_for_card<S: Store + ?Sized>(
    scheduler: &FsrsScheduler,
    store: &S,
    card: &Card,
    timing: &Timing,
) -> FsrsScheduler {
    let load_allowed = store.load_balancer_enabled().unwrap_or(true);
    scheduler_for_card_inner(scheduler, store, card, timing, load_allowed)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the card's scheduler needs the store and the collection's day"
)]
fn scheduler_for_card_inner<S: Store + ?Sized>(
    scheduler: &FsrsScheduler,
    store: &S,
    card: &Card,
    timing: &Timing,
    load_allowed: bool,
) -> FsrsScheduler {
    let home_deck_id = if card.original_deck_id == 0 {
        card.deck_id
    } else {
        card.original_deck_id
    };
    let steps = store.deck_steps(home_deck_id).unwrap_or_default();
    let max_taken = store.max_taken_secs(home_deck_id).unwrap_or(60);
    let mut deck_scheduler = scheduler
        .clone()
        .with_steps(&steps)
        .with_max_taken_secs(max_taken);
    if let Some(config) = store.deck_fsrs_config(home_deck_id).unwrap_or(None) {
        deck_scheduler =
            deck_scheduler.with_maximum_interval(config.maximum_interval);
        if !config.params.is_empty() {
            let params =
                FsrsParams::from_slice(&config.params).unwrap_or_default();
            deck_scheduler = deck_scheduler.with_params(params);
        }
    }
    if let Some(retention) =
        store.desired_retention(home_deck_id).unwrap_or(None)
    {
        deck_scheduler = deck_scheduler.with_desired_retention(retention);
    }
    if let Some(ease) = store.initial_ease(home_deck_id).unwrap_or(None) {
        deck_scheduler = deck_scheduler.with_initial_ease(ease);
    }
    if load_allowed
        && let Some(load) = store
            .load_balance(home_deck_id, card.note_id, timing)
            .unwrap_or(None)
    {
        deck_scheduler = deck_scheduler.with_load_balance(load);
    }
    // The card is being studied in a filtered deck, which owns the preview
    // delays and the rescheduling switch.
    let preview = store.filtered_deck(card.deck_id).unwrap_or(None);
    deck_scheduler.with_preview(preview)
}

/// Recomputes one card due under its deck preset after a retention or
/// weight change.
///
/// The last review time comes from the store log when readable, and the
/// card stored stamp otherwise. Returns `None` when the card keeps its
/// current schedule.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "rescheduling a card needs its scheduler, store, card and day"
)]
pub fn reschedule_card<S: Store + ?Sized>(
    scheduler: &FsrsScheduler,
    store: &S,
    card: &Card,
    timing: &Timing,
) -> Option<ranki_model::ReviewDecision> {
    // Load balance counts start today, so they only apply to a card
    // reviewed today. Older cards take plain fuzz, and skipping the
    // window query keeps a deck-wide pass off the per-card scan.
    let load_allowed = store.load_balancer_enabled().unwrap_or(true)
        && fsrs::card_elapsed_days(card, timing) == 0;
    let deck_scheduler =
        scheduler_for_card_inner(scheduler, store, card, timing, load_allowed);
    let last_review = store.last_review_secs(card.id).unwrap_or(None);
    deck_scheduler.reschedule_timed(card, timing, last_review)
}
