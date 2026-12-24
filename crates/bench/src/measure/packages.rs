use std::fs;

use ranki_format::export_apkg;
use ranki_format::import_apkg;

use super::BenchResult;
use super::NOTE_COUNT;
use super::fixture::Fixture;
use super::message;
use super::recorder::Benchmark;
use super::recorder::Recorder;
use super::recorder::Sampling;

const EXPORT: Benchmark = Benchmark {
    name: "format/export-apkg",
    criterion: "export the fixture package within 500 ms",
    budget_ms: 500.0,
    sampling: Sampling {
        samples: 5,
        repeat: 1,
        warmup: 2,
    },
};

const IMPORT: Benchmark = Benchmark {
    name: "format/import-apkg",
    criterion: "import the fixture package within 1,000 ms",
    budget_ms: 1_000.0,
    sampling: Sampling {
        samples: 5,
        repeat: 1,
        warmup: 2,
    },
};

pub(super) fn measure(
    fixture: &Fixture,
    recorder: &mut Recorder,
) -> BenchResult<()> {
    let collection = fixture.collection();
    let media = fixture.media();
    let package = fixture.package();
    recorder.measure(&EXPORT, || {
        let target = fixture.unique_path("export", "apkg");
        export_apkg(&collection, &media, &target)?;
        fs::remove_file(&target)?;
        Ok(())
    })?;
    recorder.measure(&IMPORT, || {
        let target = fixture.unique_path("import", "anki2");
        let target_media = fixture.unique_path("import-media", "");
        let report = import_apkg(&package, &target, &target_media)?;
        if report.notes != NOTE_COUNT {
            return Err(message("import returned the wrong note count"));
        }
        fs::remove_file(&target)?;
        fs::remove_dir_all(&target_media)?;
        Ok(())
    })?;
    Ok(())
}
