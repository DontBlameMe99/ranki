use std::sync::atomic::{AtomicI64, Ordering};

use ranki_core::FsrsPreset;
use ranki_core::FsrsScheduler;
use ranki_core::ReviewAnswer;

use super::BenchResult;
use super::fixture::Fixture;
use super::message;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;

const SCHEDULE: Benchmark = Benchmark {
    name: "core/fsrs/schedule",
    criterion: "one FSRS scheduling decision within 10 ms",
    budget_ms: 10.0,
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
    let fsrs = FsrsScheduler::new(FsrsPreset::default());
    let mut index = 0usize;
    let cards = fixture.cards();
    let sink = AtomicI64::new(0);
    recorder.measure(&SCHEDULE, || {
        let card = cards
            .get(index.checked_rem(cards.len()).unwrap_or(0))
            .ok_or_else(|| message("missing card"))?;
        let decision = fsrs.schedule(card, answer);
        if decision.card.id != card.id {
            return Err(message("FSRS scheduler changed the card id"));
        }
        sink.fetch_add(1, Ordering::Relaxed);
        index = index.saturating_add(1);
        Ok(())
    })?;
    if sink.load(Ordering::Relaxed) == 0 {
        return Err(message("FSRS scheduler produced no intervals"));
    }
    Ok(())
}
