//! Cached screen data: the background read of the review log and the
//! generations that keep a late result from landing.

use std::sync::{Arc, Mutex};
use std::thread;

use ranki_model::{DeckStats, Store, Timing};
use ranki_storage::ReopeningCollection;
use rune::Tx;

use crate::app::{State as AppState, UiAction, now_secs};

use super::Statistics;
use super::aggregate::{FORECAST_DAYS, build_statistics_timed};

/// Wake interval while a background read is in flight.
const POLL_SECONDS: f64 = 0.05;

/// One store read that fills the whole screen.
#[derive(Clone, Debug, Default)]
pub(super) struct Snapshot {
    modified: i64,
    next_day_at: i64,
    stats: Statistics,
    forecast: Vec<usize>,
    forecast_done_today: usize,
    totals: DeckStats,
    collection_start: i64,
}

type BuildResult = Result<Snapshot, String>;
pub(super) type PendingResult = Arc<Mutex<Option<(u64, BuildResult)>>>;

fn timing_for(state: &AppState, now: i64) -> Timing {
    state.store.timing(now).unwrap_or_else(|_| {
        let created = state
            .store
            .collection_created()
            .unwrap_or(state.statistics.collection_start);
        Timing::v1(now, created)
    })
}

const fn cache_fresh(state: &AppState, timing: &Timing) -> bool {
    let cache = &state.statistics;
    cache.error.is_none()
        && !cache.pending
        && cache.built_at == state.collection_modified
        && cache.next_day_at == timing.next_day_at
}

fn read_snapshot(store: &dyn Store, timing: &Timing, now: i64) -> BuildResult {
    let modified = store.collection_modified().map_err(|e| e.to_string())?;
    let history = store.review_history().map_err(|e| e.to_string())?;
    let offset = store.local_utc_offset(now).unwrap_or_default();
    let stats = build_statistics_timed(&history, timing, offset);
    let forecast = store.due_forecast(FORECAST_DAYS, now).unwrap_or_default();
    Ok(Snapshot {
        modified,
        next_day_at: timing.next_day_at,
        stats,
        forecast: forecast.counts,
        forecast_done_today: forecast.done_today,
        totals: store.stats(None, now).unwrap_or_default(),
        collection_start: store.collection_created().unwrap_or(0),
    })
}

fn publish(slot: &PendingResult, generation: u64, result: BuildResult) {
    let Ok(mut guard) = slot.lock() else {
        return;
    };
    if guard
        .as_ref()
        .is_none_or(|(current, _)| *current <= generation)
    {
        *guard = Some((generation, result));
    }
}

fn commit(state: &mut AppState, snapshot: Snapshot) {
    let cache = &mut state.statistics;
    cache.stats = snapshot.stats;
    cache.forecast = snapshot.forecast;
    cache.forecast_done_today = snapshot.forecast_done_today;
    cache.totals = snapshot.totals;
    cache.collection_start = snapshot.collection_start;
    cache.built_at = snapshot.modified;
    cache.next_day_at = snapshot.next_day_at;
    cache.error = None;
    cache.hover = None;
    cache.selected_day = None;
    cache.selected_bar = None;
}

/// Starts a background read of the review log when the cache is stale.
///
/// The small counters are filled inline so the first frame has data. The
/// review log, which can be large, is read on a separate connection.
pub fn refresh(state: &mut AppState, tx: &mut Tx) {
    poll(state);
    let now = now_secs();
    let timing = timing_for(state, now);
    if cache_fresh(state, &timing) {
        return;
    }
    let generation = state.statistics.generation.wrapping_add(1);
    state.statistics.generation = generation;
    state.statistics.pending = true;
    state.statistics.collection_start = state
        .store
        .collection_created()
        .unwrap_or(state.statistics.collection_start);
    let forecast = state
        .store
        .due_forecast(FORECAST_DAYS, now)
        .unwrap_or_default();
    state.statistics.forecast = forecast.counts;
    state.statistics.forecast_done_today = forecast.done_today;
    state.statistics.totals = state.store.stats(None, now).unwrap_or_default();

    let slot = Arc::clone(&state.statistics.result);
    let collection = state.options.paths.collection.clone();
    let spawned = thread::Builder::new()
        .name(String::from("ranki-statistics"))
        .spawn(move || {
            let store = ReopeningCollection::new(&collection);
            let result = read_snapshot(&store, &timing, now);
            publish(&slot, generation, result);
        });
    if spawned.is_err() {
        refresh_now(state);
    }
    poll_with_tx(state, tx);
}

/// Reads the statistics inline, for headless scenes and tests at t=0.
pub fn refresh_now(state: &mut AppState) {
    let now = now_secs();
    let timing = timing_for(state, now);
    state.statistics.generation = state.statistics.generation.wrapping_add(1);
    state.statistics.pending = false;
    if let Ok(mut guard) = state.statistics.result.lock() {
        *guard = None;
    }
    match read_snapshot(state.store.as_ref(), &timing, now) {
        Ok(snapshot) => commit(state, snapshot),
        Err(error) => state.statistics.error = Some(error),
    }
}

/// Commits a finished background read, if it is still current.
pub fn poll(state: &mut AppState) -> bool {
    let received = state
        .statistics
        .result
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some((generation, result)) = received else {
        return false;
    };
    if generation != state.statistics.generation {
        return false;
    }
    state.statistics.pending = false;
    match result {
        Ok(snapshot) => commit(state, snapshot),
        Err(error) => state.statistics.error = Some(error),
    }
    true
}

/// Same as [`poll`], re-arming the wake while a read is still in flight.
pub fn poll_with_tx(state: &mut AppState, tx: &mut Tx) -> bool {
    let changed = poll(state);
    if state.statistics.pending {
        tx.wake_at(state.clock + POLL_SECONDS);
    }
    changed
}

/// Routes a statistics action.
#[expect(
    clippy::needless_pass_by_value,
    reason = "module contract takes the shared action enum"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    if let UiAction::SetStatsRange(range) = action {
        // A new range rebuckets every chart, so the bar a tap picked no
        // longer names the bar under its key.
        if state.statistics.range != range {
            state.statistics.selected_bar = None;
        }
        state.statistics.range = range;
        return;
    }
    state.statistics.error = None;
    refresh(state, tx);
}
