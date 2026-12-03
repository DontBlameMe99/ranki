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
    clamp_desired_retention, estimated_reviews, initial_memory,
    interval_days_for_stability, raw_interval_days_for_stability,
    retrievability, review_memory,
};
pub use optimizer::{
    AUTO_OPTIMIZE_MIN_DAYS, AUTO_OPTIMIZE_MIN_REVIEWS, BATCH_SIZE, EPOCHS,
    HEALTH_CHECK_ITEMS, L2_GAMMA, LEARNING_RATE, MAX_SEQUENCE_LENGTH,
    MIN_TRAINING_ITEMS, OptimizationInput, OptimizationReport,
    OptimizationTrigger, RANDOM_SEED, ReviewRecord, day_gate, optimize,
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
/// Collections with the load balancer on also spread the card across the days
/// near its interval.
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
    let home_deck_id = if card.original_deck_id == 0 {
        card.deck_id
    } else {
        card.original_deck_id
    };
    let steps = store.deck_steps(home_deck_id).unwrap_or_default();
    let max_taken = store.max_taken_secs(home_deck_id).unwrap_or(60);
    let mut deck_scheduler =
        scheduler.with_steps(&steps).with_max_taken_secs(max_taken);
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
    if let Some(load) = store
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
