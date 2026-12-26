#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
//! Anki-compatible FSRS scheduling. Step delays use Unix seconds;
//! review intervals use day numbers.

mod fsrs;
mod optimizer;
pub mod plan;
pub(crate) mod shared;
mod store;

#[cfg(test)]
mod tests;

pub use fsrs::{
    ANKI_DEFAULT_PARAMS, CardMemory, CardStamp, EstimateInput, FsrsParams,
    FsrsPreset, FsrsScheduler, IntervalPolicy, RetrievabilityClock,
    RetrievabilityQuery, ReviewEstimator, card_memories,
    card_relative_retrievability, card_retrievability, clamp_desired_retention,
};
pub use optimizer::{
    AUTO_OPTIMIZE_MIN_REVIEWS, MIN_TRAINING_ITEMS, OptimizationInput,
    OptimizationReport, OptimizationTrigger, ReviewRecord, day_gate, optimize,
    should_auto_optimize,
};
pub use shared::{ReviewAnswer, ReviewTime};
pub use store::Store;

use ranki_model::Card;
use ranki_model::LoadBalance;
use ranki_model::ReviewDecision;
use ranki_model::Settings;
use ranki_model::Timing;

#[must_use]
pub fn from_settings(settings: &Settings) -> FsrsScheduler {
    let params = fsrs::FsrsParams::from_slice(&settings.fsrs_params)
        .unwrap_or_default()
        .with_decay(settings.fsrs_decay);
    FsrsScheduler::new(FsrsPreset {
        desired_retention: settings.desired_retention,
        ..FsrsPreset::default()
    })
    .with_params(params)
}

fn apply_deck_params(
    scheduler: FsrsScheduler,
    config: &ranki_model::DeckFsrsConfig,
) -> FsrsScheduler {
    if config.params.is_empty() {
        return scheduler;
    }
    let params =
        fsrs::FsrsParams::from_slice(&config.params).unwrap_or_default();
    scheduler.with_params(params)
}

pub struct StoreScheduler<'a, S: Store + ?Sized> {
    scheduler: &'a FsrsScheduler,
    store: &'a S,
}

impl<'a, S: Store + ?Sized> StoreScheduler<'a, S> {
    #[must_use]
    pub const fn new(scheduler: &'a FsrsScheduler, store: &'a S) -> Self {
        Self { scheduler, store }
    }

    fn deck_overrides(&self, card: &Card) -> FsrsScheduler {
        let home_deck_id = card.home_deck_id();
        let steps = self.store.deck_steps(home_deck_id).unwrap_or_default();
        let max_taken = self.store.max_taken_secs(home_deck_id).unwrap_or(60);
        let mut deck_scheduler = self
            .scheduler
            .clone()
            .with_steps(steps)
            .with_max_taken_secs(max_taken);
        if let Some(config) =
            self.store.deck_fsrs_config(home_deck_id).unwrap_or(None)
        {
            deck_scheduler =
                deck_scheduler.with_maximum_interval(config.maximum_interval);
            deck_scheduler = apply_deck_params(deck_scheduler, &config);
        }
        if let Some(retention) =
            self.store.desired_retention(home_deck_id).unwrap_or(None)
        {
            deck_scheduler = deck_scheduler.with_desired_retention(retention);
        }
        if let Some(ease) =
            self.store.initial_ease(home_deck_id).unwrap_or(None)
        {
            deck_scheduler = deck_scheduler.with_initial_ease(ease);
        }
        let preview = self.store.filtered_deck(card.deck_id).unwrap_or(None);
        deck_scheduler.with_preview(preview)
    }

    fn load_balance(
        &self,
        card: &Card,
        timing: &Timing,
    ) -> Option<LoadBalance> {
        if !self.store.load_balancer_enabled().unwrap_or(true) {
            return None;
        }
        self.store.load_balance(card, timing).unwrap_or(None)
    }

    #[must_use]
    pub fn for_card(&self, card: &Card, timing: &Timing) -> FsrsScheduler {
        let deck_scheduler = self.deck_overrides(card);
        match self.load_balance(card, timing) {
            Some(load) => deck_scheduler.with_load_balance(load),
            None => deck_scheduler,
        }
    }

    #[must_use]
    pub fn reschedule(
        &self,
        card: &Card,
        timing: &Timing,
    ) -> Option<ReviewDecision> {
        let base = self.deck_overrides(card);
        let load = if fsrs::card_elapsed_days(card, timing) == 0 {
            self.load_balance(card, timing)
        } else {
            None
        };
        let deck_scheduler = match load {
            Some(loaded) => base.with_load_balance(loaded),
            None => base,
        };
        let last_review = self.store.last_review_secs(card.id).unwrap_or(None);
        deck_scheduler
            .reschedule_timed(card, ReviewTime::new(*timing, last_review))
    }
}
