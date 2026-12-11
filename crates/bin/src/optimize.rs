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
use std::borrow::Cow;
use std::collections::HashSet;

const SECONDS_PER_DAY: i64 = 86_400;
const MILLIS_PER_DAY: i64 = 86_400_000;

/// Runs one optimizer pass when the documented trigger policy allows it.
///
/// Accepted weights are written into each deck preset, which is the source
/// of truth scheduling reads, so the fit takes effect on decks whose preset
/// already carries weights. Config keeps a mirror of the first accepted fit
/// for stores without presets and for the fallback scheduler model. The
/// config-only part of the trigger policy is checked before the review log
/// is read, so the day gate rejects most sessions without a query. Review
/// counters refresh once that gate passes. A count query rejects sessions
/// below the review threshold before the full history is loaded.
pub(super) fn maybe_auto_optimize(
    store: &mut dyn Store,
    config: &mut Config,
    timing: &ranki_model::Timing,
) {
    if !config.scheduler.auto_optimize {
        return;
    }
    if !store.fsrs_enabled().unwrap_or(true) {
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
    let presets = query_or_warn(store.deck_presets()).unwrap_or_default();
    if presets.is_empty() {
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
        return;
    }
    if let Some(params) = optimize_presets(store, config, &records, presets) {
        config.scheduler.params = params.weights().to_vec();
        config.scheduler.decay = params.decay();
        config.scheduler.last_optimized = today;
        config.scheduler.reviews_since = 0;
    }
}

/// Records at or after `cutoff_ms`, with each card sequence restarted there.
///
/// The first kept record of a card carries no elapsed days, because its
/// predecessor fell before the cutoff and cannot start a training item.
/// Without a cutoff the records are borrowed unchanged.
fn records_after_cutoff(
    records: &[ReviewRecord],
    cutoff_ms: Option<i64>,
) -> Cow<'_, [ReviewRecord]> {
    let Some(cutoff) = cutoff_ms else {
        return Cow::Borrowed(records);
    };
    let mut seen = HashSet::new();
    let mut kept: Vec<ReviewRecord> = records
        .iter()
        .copied()
        .filter(|record| record.review_ms >= cutoff)
        .map(|mut record| {
            // Only kinds the optimizer trains on can start a card sequence.
            // A Manual or Rescheduled entry after the cutoff must not spend
            // the restart on a record training then drops.
            let trainable = matches!(
                record.kind,
                RevLogKind::Learn | RevLogKind::Review | RevLogKind::Relearn
            );
            if trainable && seen.insert(record.card_id) {
                record.elapsed_days = 0;
            }
            record
        })
        .collect();
    kept.shrink_to_fit();
    Cow::Owned(kept)
}

/// Fits each preset from its own weights and records after its ignore date.
///
/// Returns the first accepted fit, kept as the config mirror.
#[expect(
    clippy::too_many_arguments,
    reason = "a preset weighting run needs its store, config, records and presets"
)]
fn optimize_presets(
    store: &mut dyn Store,
    config: &Config,
    records: &[ReviewRecord],
    presets: Vec<ranki_model::DeckPreset>,
) -> Option<FsrsParams> {
    let mut mirror: Option<FsrsParams> = None;
    for preset in presets {
        let cutoff = ignore_cutoff_ms(&preset.ignore_revlogs_before_date);
        if cutoff.is_none()
            && !preset.ignore_revlogs_before_date.trim().is_empty()
        {
            eprintln!(
                "ranki: auto-optimize: ignoring invalid ignoreRevlogsBeforeDate {:?} for preset {}",
                preset.ignore_revlogs_before_date, preset.id
            );
        }
        let filtered = records_after_cutoff(records, cutoff);
        let current = if preset.fsrs_params().is_empty() {
            configured_params(config)
        } else {
            FsrsParams::from_slice(preset.fsrs_params()).unwrap_or_default()
        };
        let report = ranki_core::optimize(&OptimizationInput {
            records: &filtered,
            current_params: &current,
        });
        if report.items < MIN_TRAINING_ITEMS || !report.accepted {
            continue;
        }
        // Reread the preset before writing, so a fit that ran across edits
        // in the open window grafts weights onto current values and never
        // resurrects a preset deleted meanwhile.
        let Some(mut fresh) =
            query_or_warn(store.deck_presets()).and_then(|presets| {
                presets.into_iter().find(|item| item.id == preset.id)
            })
        else {
            continue;
        };
        fresh.fsrs_params_6 = report.params.weights().to_vec();
        fresh.fsrs_params_5.clear();
        fresh.fsrs_params_4.clear();
        match store.write_preset(&fresh) {
            Ok(()) if mirror.is_none() => mirror = Some(report.params.clone()),
            Ok(()) => {}
            Err(error) => eprintln!("ranki: auto-optimize: {error}"),
        }
    }
    mirror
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
        // Manual scheduling rows (reschedule, set due date, forget) are not
        // answers. They must not become the predecessor a later rated
        // review measures its elapsed days from.
        if !matches!(
            log.kind,
            RevLogKind::Learn | RevLogKind::Review | RevLogKind::Relearn
        ) {
            continue;
        }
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
            review_ms: log.id,
        });
    }
    records
}

/// Milliseconds at the start of an `ignoreRevlogsBeforeDate` day, UTC.
///
/// Anki stores the date as `YYYY-MM-DD`. An empty or invalid value returns
/// `None`, which keeps every record.
fn ignore_cutoff_ms(value: &str) -> Option<i64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let month_index = usize::try_from(month.checked_sub(1)?).ok()?;
    if day == 0 || day > *month_days.get(month_index)? {
        return None;
    }
    let days = days_from_civil(year, i64::from(month), i64::from(day));
    Some(days.saturating_mul(MILLIS_PER_DAY))
}

/// Days from 1970-01-01 to a civil date (Hinnant's algorithm).
#[expect(
    clippy::arithmetic_side_effects,
    reason = "civil conversion on a validated year, month and day"
)]
#[expect(
    clippy::integer_division,
    reason = "the civil algorithm divides by fixed calendar constants"
)]
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let era = shifted_year.div_euclid(400);
    let year_of_era = shifted_year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

pub(super) fn configured_params(config: &Config) -> FsrsParams {
    let params =
        FsrsParams::from_slice(&config.scheduler.params).unwrap_or_default();
    params.with_decay(config.scheduler.decay)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use ranki_model::BrowseCard;
    use ranki_model::Card;
    use ranki_model::CardType;
    use ranki_model::Deck;
    use ranki_model::DeckFsrsConfig;
    use ranki_model::DeckPreset;
    use ranki_model::DeckStats;
    use ranki_model::DeckSteps;
    use ranki_model::DeckTotals;
    use ranki_model::DueForecast;
    use ranki_model::Id;
    use ranki_model::NewNote;
    use ranki_model::Note;
    use ranki_model::NoteModel;
    use ranki_model::Rating;
    use ranki_model::ReviewDecision;
    use ranki_model::Timing;
    use ranki_storage::Collection;

    use ranki_model::Config;
    use ranki_model::RevLog;
    use ranki_model::RevLogKind;
    use ranki_model::Store;
    use ranki_model::StoreError;

    use super::MILLIS_PER_DAY;
    use super::maybe_auto_optimize;

    struct FakeStore {
        _dir: tempfile::TempDir,
        inner: Collection,
        history: Vec<RevLog>,
        presets: Mutex<Vec<DeckPreset>>,
    }

    impl FakeStore {
        fn new(history: Vec<RevLog>, preset: DeckPreset) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let inner =
                Collection::create(&dir.path().join("collection.anki2"))
                    .expect("collection");
            Self {
                _dir: dir,
                inner,
                history,
                presets: Mutex::new(vec![preset]),
            }
        }

        fn preset(&self) -> DeckPreset {
            self.presets
                .lock()
                .expect("presets")
                .first()
                .expect("preset")
                .clone()
        }
    }

    impl Store for FakeStore {
        fn decks(&self) -> Result<Vec<Deck>, StoreError> {
            self.inner.decks()
        }
        fn create_deck(&mut self, name: &str) -> Result<Deck, StoreError> {
            self.inner.create_deck(name)
        }
        fn models(&self) -> Result<Vec<NoteModel>, StoreError> {
            self.inner.models()
        }
        fn models_with_cards(&self) -> Result<Vec<Id>, StoreError> {
            self.inner.models_with_cards()
        }
        fn model_note_counts(&self) -> Result<HashMap<Id, usize>, StoreError> {
            self.inner.model_note_counts()
        }
        fn tags(&self) -> Result<Vec<String>, StoreError> {
            self.inner.tags()
        }
        fn tag_counts(&self) -> Result<Vec<ranki_model::TagUsage>, StoreError> {
            self.inner.tag_counts()
        }
        fn find_cards(&self, query: &str) -> Result<Vec<Id>, StoreError> {
            self.inner.find_cards(query)
        }
        fn browse_cards(
            &self,
            query: &str,
        ) -> Result<Vec<BrowseCard>, StoreError> {
            self.inner.browse_cards(query)
        }
        fn due_cards(
            &self,
            deck_id: Option<Id>,
            limit: usize,
            now_secs: i64,
        ) -> Result<Vec<Card>, StoreError> {
            self.inner.due_cards(deck_id, limit, now_secs)
        }
        fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
            self.inner.learn_ahead_secs()
        }
        fn deck_steps(&self, deck_id: Id) -> Result<DeckSteps, StoreError> {
            self.inner.deck_steps(deck_id)
        }
        fn deck_fsrs_config(
            &self,
            _deck_id: Id,
        ) -> Result<Option<DeckFsrsConfig>, StoreError> {
            Ok(Some(DeckFsrsConfig {
                params: self.preset().fsrs_params().to_vec(),
                maximum_interval: 36_500,
            }))
        }
        fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
            self.inner.load_balancer_enabled()
        }
        fn fsrs_enabled(&self) -> Result<bool, StoreError> {
            self.inner.fsrs_enabled()
        }
        fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
            self.inner.collection_warnings()
        }
        fn max_taken_secs(&self, deck_id: Id) -> Result<u32, StoreError> {
            self.inner.max_taken_secs(deck_id)
        }
        fn last_review_secs(
            &self,
            card_id: Id,
        ) -> Result<Option<i64>, StoreError> {
            self.inner.last_review_secs(card_id)
        }
        fn deck_presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
            Ok(self.presets.lock().expect("presets").clone())
        }
        #[expect(
            clippy::excessive_nesting,
            reason = "the fake store replaces one captured preset"
        )]
        fn write_preset(
            &mut self,
            preset: &DeckPreset,
        ) -> Result<(), StoreError> {
            let mut presets = self.presets.lock().expect("presets");
            if let Some(slot) =
                presets.iter_mut().find(|item| item.id == preset.id)
            {
                *slot = preset.clone();
            } else {
                presets.push(preset.clone());
            }
            Ok(())
        }
        fn card(&self, id: Id) -> Result<Option<Card>, StoreError> {
            self.inner.card(id)
        }
        fn note(&self, id: Id) -> Result<Option<Note>, StoreError> {
            self.inner.note(id)
        }
        fn cards_with_notes(
            &self,
            ids: &[Id],
        ) -> Result<Vec<ranki_model::CardWithNote>, StoreError> {
            self.inner.cards_with_notes(ids)
        }
        fn add_note(&mut self, note: &NewNote) -> Result<Vec<Id>, StoreError> {
            self.inner.add_note(note)
        }
        fn update_note(
            &mut self,
            note: &Note,
            deck_id: Id,
        ) -> Result<(), StoreError> {
            self.inner.update_note(note, deck_id)
        }
        fn update_note_type(
            &mut self,
            note: &Note,
        ) -> Result<Vec<Id>, StoreError> {
            self.inner.update_note_type(note)
        }
        fn apply_review(
            &mut self,
            decision: &ReviewDecision,
        ) -> Result<Id, StoreError> {
            self.inner.apply_review(decision)
        }
        fn undo_review(
            &mut self,
            before: &Card,
            revlog_id: Id,
        ) -> Result<bool, StoreError> {
            self.inner.undo_review(before, revlog_id)
        }
        fn review_history(&self) -> Result<Vec<RevLog>, StoreError> {
            Ok(self.history.clone())
        }
        fn review_count_since(
            &self,
            _cutoff_ms: i64,
        ) -> Result<u32, StoreError> {
            Ok(2_000)
        }
        fn due_forecast(
            &self,
            days: usize,
            now_secs: i64,
        ) -> Result<DueForecast, StoreError> {
            self.inner.due_forecast(days, now_secs)
        }
        fn stats(
            &self,
            deck_id: Option<Id>,
            now_secs: i64,
        ) -> Result<DeckStats, StoreError> {
            self.inner.stats(deck_id, now_secs)
        }
        fn deck_stats(&self, now_secs: i64) -> Result<DeckTotals, StoreError> {
            self.inner.deck_stats(now_secs)
        }
        fn collection_modified(&self) -> Result<i64, StoreError> {
            self.inner.collection_modified()
        }
        fn collection_created(&self) -> Result<i64, StoreError> {
            self.inner.collection_created()
        }
        fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
            self.inner.timing(now_secs)
        }
    }

    fn timing() -> Timing {
        // Keep the clock in the past. Scheduling stamps revlog ids from it
        // through a process wide counter, and ids ahead of the wall clock
        // fail identifier validation in parallel tests.
        Timing {
            now: 1_600_000_000,
            days_elapsed: 100,
            next_day_at: 1_600_086_400,
        }
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the synthetic history builder walks card pairs"
    )]
    fn history(cards: i64, elapsed_days: i64) -> Vec<RevLog> {
        let mut logs = Vec::new();
        for index in 0..cards {
            let first = 1_700_000_000_000_i64.saturating_add(
                index
                    .saturating_mul(elapsed_days.saturating_add(1))
                    .saturating_mul(MILLIS_PER_DAY),
            );
            let second = first
                .saturating_add(elapsed_days.saturating_mul(MILLIS_PER_DAY));
            for (id, ease, kind) in [
                (first, Rating::Easy.code(), RevLogKind::Learn),
                (second, Rating::Again.code(), RevLogKind::Review),
            ] {
                logs.push(RevLog {
                    id,
                    card_id: 100_i64.saturating_add(index),
                    usn: -1,
                    ease,
                    interval: 0,
                    last_interval: 0,
                    factor: 0,
                    time_ms: 0,
                    kind,
                });
            }
        }
        logs
    }

    fn default_preset() -> DeckPreset {
        DeckPreset {
            fsrs_params_6: ranki_core::ANKI_DEFAULT_PARAMS.to_vec(),
            ..DeckPreset::default()
        }
    }

    fn review_card() -> Card {
        Card {
            id: 7,
            note_id: 3,
            deck_id: 1,
            ordinal: 0,
            modified: 1_600_000_000,
            usn: -1,
            card_type: CardType::New,
            queue: ranki_model::CardQueue::New,
            due: 0,
            interval: 10,
            factor: 2_500,
            reps: 5,
            lapses: 0,
            left: 0,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
        }
    }

    fn easy_interval(store: &FakeStore) -> i32 {
        let scheduler = ranki_core::scheduler_for_card(
            &ranki_core::FsrsScheduler::new(ranki_core::FsrsPreset {
                enable_fuzzing: false,
                ..ranki_core::FsrsPreset::default()
            }),
            store,
            &review_card(),
            &timing(),
        );
        scheduler
            .schedule_timed(&review_card(), Rating::Easy, &timing(), None, 0)
            .expect("decision")
            .card
            .interval
    }

    #[test]
    fn optimized_weights_reach_the_preset_and_change_the_interval() {
        let mut store = FakeStore::new(history(1_200, 1), default_preset());
        let before = easy_interval(&store);
        let mut config = Config::default();
        maybe_auto_optimize(&mut store, &mut config, &timing());
        let after_preset = store.preset();
        assert_ne!(
            after_preset.fsrs_params(),
            ranki_core::ANKI_DEFAULT_PARAMS.as_slice(),
            "the preset keeps the default weights, so optimization is shadowed"
        );
        let after = easy_interval(&store);
        assert_ne!(before, after, "interval {before} -> {after}");
    }
    #[test]
    fn ignore_revlogs_before_date_filters_the_preset_run() {
        use super::ignore_cutoff_ms;
        assert_eq!(ignore_cutoff_ms(""), None);
        assert_eq!(ignore_cutoff_ms("2024-01-01"), Some(1_704_067_200_000));
        assert_eq!(ignore_cutoff_ms("2023-02-29"), None);

        let mut preset = default_preset();
        // History spans from 2023-11-14 in 366-day steps. A 2220 cutoff
        // leaves fewer than MIN_TRAINING_ITEMS pairs, so nothing is written.
        preset.ignore_revlogs_before_date = String::from("2220-01-01");
        let mut store = FakeStore::new(history(200, 365), preset);
        let mut config = Config::default();
        maybe_auto_optimize(&mut store, &mut config, &timing());
        assert_eq!(
            store.preset().fsrs_params(),
            ranki_core::ANKI_DEFAULT_PARAMS.as_slice(),
            "filtered training records must not rewrite the preset"
        );
    }

    #[test]
    fn ignore_date_restarts_each_card_sequence_at_the_cutoff() {
        use ranki_core::ReviewRecord as Record;
        let record = |card_id, review_ms, elapsed_days, kind| Record {
            card_id,
            rating: Rating::Good,
            elapsed_days,
            kind,
            review_ms,
        };
        let records = [
            record(1, 1_680_000_000_000, 0, RevLogKind::Learn),
            record(1, 1_710_000_000_000, 5, RevLogKind::Manual),
            record(1, 1_720_000_000_000, 400, RevLogKind::Review),
            record(1, 1_722_592_000_000, 30, RevLogKind::Review),
            record(2, 1_680_000_000_000, 0, RevLogKind::Learn),
            record(2, 1_720_000_000_000, 400, RevLogKind::Review),
        ];
        let kept =
            super::records_after_cutoff(&records, Some(1_704_067_200_000));
        let elapsed: Vec<u32> =
            kept.iter().map(|item| item.elapsed_days).collect();
        assert_eq!(elapsed, [5, 0, 30, 0]);
    }
}
