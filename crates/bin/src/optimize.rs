#![expect(
    clippy::redundant_pub_crate,
    reason = "helpers are shared only with the crate root"
)]
//! Auto-optimization at session and sync boundaries.

use ranki_core::AUTO_OPTIMIZE_MIN_REVIEWS;
use ranki_core::FsrsParams;
use ranki_core::MIN_TRAINING_ITEMS;
use ranki_core::OptimizationInput;
use ranki_core::ReviewRecord;
use ranki_core::day_gate;
use ranki_core::should_auto_optimize;
use ranki_model::Config;
use ranki_model::RevLog;
use ranki_model::RevLogKind;
use ranki_model::Store;
use ranki_model::StoreError;

const SECONDS_PER_DAY: i64 = 86_400;
const MILLIS_PER_DAY: i64 = 86_400_000;

/// Runs one optimizer pass when the documented trigger policy allows it.
///
/// The config is updated with the fitted weights and reset counters when a
/// pass ran. The config-only part of the trigger policy is checked before the
/// review log is read, so the day gate rejects most sessions without a query.
/// Review counters refresh once that gate passes. A count query rejects sessions
/// below the review threshold before the full history is loaded.
pub(super) fn maybe_auto_optimize(
    store: &dyn Store,
    config: &mut Config,
    timing: &ranki_model::Timing,
) {
    if !config.scheduler.auto_optimize {
        return;
    }
    let today = timing.days_elapsed;
    if !day_gate(u64::from(today), u64::from(config.scheduler.last_optimized)) {
        return;
    }
    let cutoff_ms = review_cutoff_ms(timing, config.scheduler.last_optimized);
    let Some(reviews_since) =
        query_or_warn(store.review_count_since(cutoff_ms))
    else {
        return;
    };
    config.scheduler.reviews_since = reviews_since;
    if reviews_since < AUTO_OPTIMIZE_MIN_REVIEWS {
        return;
    }
    let Some(history) = query_or_warn(store.review_history()) else {
        return;
    };
    let records = review_records(&history);
    let usable_items = records
        .iter()
        .filter(|record| {
            record.elapsed_days > 0
                && matches!(
                    record.kind,
                    RevLogKind::Learn
                        | RevLogKind::Review
                        | RevLogKind::Relearn
                )
        })
        .count();
    let trigger = ranki_core::OptimizationTrigger {
        days_since_last_optimization: today
            .saturating_sub(config.scheduler.last_optimized),
        reviews_since_last_optimization: reviews_since,
        usable_items,
        optimization_running: false,
    };
    if !should_auto_optimize(trigger) {
        return;
    }
    let current = configured_params(config);
    let report = ranki_core::optimize(&OptimizationInput {
        records: &records,
        current_params: &current,
    });
    if report.items < MIN_TRAINING_ITEMS || !report.accepted {
        return;
    }
    config.scheduler.params = report.params.weights().to_vec();
    config.scheduler.decay = report.params.decay();
    config.scheduler.last_optimized = today;
    config.scheduler.reviews_since = 0;
}

/// Runs a store query, reporting a failure and skipping the pass.
fn query_or_warn<T>(result: Result<T, StoreError>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("ranki: auto-optimize: {error}");
            None
        }
    }
}

/// Milliseconds since the last optimization day, on the collection clock.
fn review_cutoff_ms(timing: &ranki_model::Timing, last_optimized: u32) -> i64 {
    let days = timing.days_elapsed.saturating_sub(last_optimized);
    timing
        .now
        .saturating_sub(i64::from(days).saturating_mul(SECONDS_PER_DAY))
        .saturating_mul(1_000)
}
fn review_records(history: &[RevLog]) -> Vec<ReviewRecord> {
    let mut records = Vec::with_capacity(history.len());
    let mut previous: Option<(i64, i64)> = None;
    for log in history {
        let elapsed_days = previous
            .filter(|(card_id, _)| *card_id == log.card_id)
            .map_or(0, |(_, previous_id)| {
                let millis = log.id.saturating_sub(previous_id);
                u32::try_from(millis.div_euclid(MILLIS_PER_DAY))
                    .unwrap_or(u32::MAX)
            });
        previous = Some((log.card_id, log.id));
        records.push(ReviewRecord {
            card_id: log.card_id,
            rating: ranki_model::Rating::from_code(log.ease)
                .unwrap_or(ranki_model::Rating::Good),
            elapsed_days,
            kind: log.kind,
        });
    }
    records
}

pub(super) fn configured_params(config: &Config) -> FsrsParams {
    let params =
        FsrsParams::from_slice(&config.scheduler.params).unwrap_or_default();
    params.with_decay(config.scheduler.decay)
}
