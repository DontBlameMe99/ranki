//! Anki-compatible FSRS scheduling. Step delays use Unix seconds;
//! review intervals use day numbers.

mod fsrs;
mod optimizer;
pub mod plan;
pub(crate) mod shared;

#[cfg(test)]
mod tests;

pub use fsrs::{
    ANKI_DEFAULT_PARAMS, CardMemory, FsrsParams, FsrsPreset, FsrsScheduler,
    card_memories, card_relative_retrievability, card_retrievability,
    clamp_desired_retention, estimated_reviews,
};
pub use optimizer::{
    AUTO_OPTIMIZE_MIN_REVIEWS, MIN_TRAINING_ITEMS, OptimizationInput,
    OptimizationReport, OptimizationTrigger, ReviewRecord, day_gate, optimize,
    should_auto_optimize,
};

use ranki_model::{Card, Settings, Store, Timing};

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
        .with_steps(steps)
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
    let preview = store.filtered_deck(card.deck_id).unwrap_or(None);
    deck_scheduler.with_preview(preview)
}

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
    let load_allowed = store.load_balancer_enabled().unwrap_or(true)
        && fsrs::card_elapsed_days(card, timing) == 0;
    let deck_scheduler =
        scheduler_for_card_inner(scheduler, store, card, timing, load_allowed);
    let last_review = store.last_review_secs(card.id).unwrap_or(None);
    deck_scheduler.reschedule_timed(card, timing, last_review)
}
