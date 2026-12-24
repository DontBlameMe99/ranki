use std::path::Path;
use std::process::Command;
use std::process::Output;

use super::BenchResult;
use super::fixture::Fixture;
use super::message;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;

const DECKS: Benchmark = Benchmark {
    name: "process/cli/decks",
    criterion: "start ranki and list decks within 500 ms",
    budget_ms: 500.0,
    sampling: Sampling {
        samples: 7,
        repeat: 1,
        warmup: 2,
    },
};

const SEARCH: Benchmark = Benchmark {
    name: "process/cli/search",
    criterion: "start ranki and search the fixture within 500 ms",
    budget_ms: 500.0,
    sampling: Sampling {
        samples: 7,
        repeat: 1,
        warmup: 2,
    },
};

pub(super) fn measure(
    fixture: &Fixture,
    binary: &Path,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    recorder.measure(&DECKS, || {
        let output = run(fixture, binary, &["decks"])?;
        if !output.status.success()
            || !String::from_utf8_lossy(&output.stdout).contains("Default")
        {
            return Err(message("ranki decks failed"));
        }
        Ok(())
    })?;
    recorder.measure(&SEARCH, || {
        let output = run(fixture, binary, &["search", "unique42"])?;
        if !output.status.success() {
            return Err(message("ranki search failed"));
        }
        Ok(())
    })?;
    Ok(())
}

fn run(
    fixture: &Fixture,
    binary: &Path,
    arguments: &[&str],
) -> BenchResult<Output> {
    let collection_path = fixture.collection();
    let collection = collection_path
        .to_str()
        .ok_or_else(|| message("collection path is not valid UTF-8"))?;
    let output = Command::new(binary)
        .env("RANKI_DATA_DIR", fixture.directory())
        .args(["--collection", collection])
        .args(arguments)
        .output()?;
    Ok(output)
}
