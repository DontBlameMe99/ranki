use std::cell::RefCell;

use ranki_ui::BenchKey;

use super::BenchResult;
use super::fixture::Fixture;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;
use super::recorder::Trial;

const IDLE: Benchmark = Benchmark {
    name: "gui/frame/idle",
    criterion: "render one review frame without a native window within 100 ms",
    budget_ms: 100.0,
    sampling: Sampling {
        samples: 10,
        repeat: 1,
        warmup: 3,
    },
};

const REVEAL: Benchmark = Benchmark {
    name: "gui/frame/reveal",
    criterion: "render the answer reveal frame within 100 ms",
    budget_ms: 100.0,
    sampling: Sampling {
        samples: 10,
        repeat: 1,
        warmup: 2,
    },
};

pub(super) fn measure(
    fixture: &Fixture,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    let app = RefCell::new(fixture.app()?);
    recorder.measure(&IDLE, || {
        app.borrow_mut().frame(None);
        Ok(())
    })?;
    recorder.measure_trial(
        &REVEAL,
        Trial::new(
            || {
                app.borrow_mut().reset();
                Ok(())
            },
            || {
                let mut revealed = app.borrow_mut();
                revealed.frame(Some(BenchKey::Space));
                revealed.frame(None);
                Ok(())
            },
        ),
    )
}
