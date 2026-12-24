use ranki_core::FsrsPreset;
use ranki_core::FsrsScheduler;
use ranki_core::ReviewAnswer;
use ranki_core::Store;
use ranki_model::DueCardsQuery;
use ranki_storage::Collection;

use super::BenchResult;
use super::NOTE_COUNT;
use super::REVIEW_COUNT;
use super::fixture::Fixture;
use super::message;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;

const OPEN: Benchmark = Benchmark {
    name: "storage/collection/open",
    criterion: "open an existing collection within 50 ms",
    budget_ms: 50.0,
    sampling: Sampling {
        samples: 10,
        repeat: 1,
        warmup: 2,
    },
};

const SEARCH_COMMON: Benchmark = Benchmark {
    name: "storage/search/common",
    criterion: "search 2,000 notes for a common term within 50 ms",
    budget_ms: 50.0,
    sampling: Sampling {
        samples: 10,
        repeat: 2,
        warmup: 3,
    },
};

const SEARCH_MISSING: Benchmark = Benchmark {
    name: "storage/search/missing",
    criterion: "search 2,000 notes for a missing term within 20 ms",
    budget_ms: 20.0,
    sampling: Sampling {
        samples: 10,
        repeat: 5,
        warmup: 3,
    },
};

const DUE: Benchmark = Benchmark {
    name: "storage/due/50",
    criterion: "load 50 due cards within 50 ms",
    budget_ms: 50.0,
    sampling: Sampling {
        samples: 10,
        repeat: 2,
        warmup: 3,
    },
};

const STATS: Benchmark = Benchmark {
    name: "storage/stats",
    criterion: "compute collection statistics within 20 ms",
    budget_ms: 20.0,
    sampling: Sampling {
        samples: 10,
        repeat: 5,
        warmup: 3,
    },
};

const REVIEW_WRITE: Benchmark = Benchmark {
    name: "storage/review/write",
    criterion: "persist one scheduled review within 100 ms",
    budget_ms: 100.0,
    sampling: Sampling {
        samples: 10,
        repeat: 20,
        warmup: 3,
    },
};

pub(super) fn measure(
    fixture: &Fixture,
    answer: ReviewAnswer,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    measure_open(fixture, recorder)?;
    measure_queries(fixture, recorder)?;
    measure_review_write(fixture, answer, recorder)
}

fn measure_open(fixture: &Fixture, recorder: &mut Recorder) -> BenchResult<()> {
    let collection = fixture.collection();
    recorder.measure(&OPEN, || {
        let store = Collection::open(&collection)?;
        drop(store);
        Ok(())
    })
}

fn measure_queries(
    fixture: &Fixture,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    let collection = fixture.collection();
    let store = Collection::open(&collection)?;
    let now = fixture.now();
    recorder.measure(&SEARCH_COMMON, || {
        let found = store.find_cards("Common")?;
        if found.len() != NOTE_COUNT {
            return Err(message(
                "common search returned the wrong number of cards",
            ));
        }
        Ok(())
    })?;
    recorder.measure(&SEARCH_MISSING, || {
        let found = store.find_cards("zzq")?;
        if !found.is_empty() {
            return Err(message("missing search returned cards"));
        }
        Ok(())
    })?;
    recorder.measure(&DUE, || {
        let due = store.due_cards(DueCardsQuery::all(REVIEW_COUNT), now)?;
        if due.len() != REVIEW_COUNT {
            return Err(message(
                "due query returned the wrong number of cards",
            ));
        }
        Ok(())
    })?;
    recorder.measure(&STATS, || {
        let stats = store.stats(None, now)?;
        if stats.total_cards != NOTE_COUNT {
            return Err(message("stats returned the wrong card count"));
        }
        Ok(())
    })?;
    drop(store);
    Ok(())
}

fn measure_review_write(
    fixture: &Fixture,
    answer: ReviewAnswer,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    let fsrs = FsrsScheduler::new(FsrsPreset::default());
    let collection = fixture.collection();
    let mut store = Collection::open(&collection)?;
    let mut index = 0usize;
    let cards = fixture.cards();
    recorder.measure(&REVIEW_WRITE, || {
        let fixture_card = cards
            .get(index.checked_rem(cards.len()).unwrap_or(0))
            .ok_or_else(|| message("missing fixture card"))?;
        let card = store
            .card(fixture_card.id)?
            .ok_or_else(|| message("review card is missing"))?;
        let decision = fsrs.schedule(&card, answer);
        store.apply_review(&decision)?;
        index = index.saturating_add(1);
        Ok(())
    })?;
    drop(store);
    Ok(())
}
