#!/usr/bin/env python3
"""Adapt the copied benchmark harness to the core/model APIs of older variants."""

import pathlib
import sys


def replace(path: pathlib.Path, old: str, new: str) -> None:
    text = path.read_text(encoding="utf-8")
    if old not in text:
        raise SystemExit(f"bench compatibility: missing expected text in {path}")
    path.write_text(text.replace(old, new, 1), encoding="utf-8")


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: bench_compat.py <variant-root>")
    root = pathlib.Path(sys.argv[1])
    core = root / "crates/core/src/lib.rs"
    if "ReviewAnswer" in core.read_text(encoding="utf-8"):
        return 0

    bench = root / "crates/bench/src"
    measure = bench / "measure.rs"
    for line in (
        "use ranki_core::ReviewAnswer;\n",
        "use ranki_core::ReviewTime;\n",
        "use ranki_model::Rating;\n",
        "use ranki_model::Timing;\n",
    ):
        replace(measure, line, "")
    replace(
        measure,
        "    let timing = Timing::v1(fixture.now, fixture.created);\n"
        "    let answer = ReviewAnswer::new(Rating::Good, ReviewTime::at(timing));\n"
        "    fsrs::measure(&fixture, answer, &mut recorder)?;\n"
        "    storage::measure(&fixture, answer, &mut recorder)?;\n",
        "    fsrs::measure(&fixture, &mut recorder)?;\n"
        "    storage::measure(&fixture, &mut recorder)?;\n",
    )

    legacy = "pub trait Scheduler" in core.read_text(encoding="utf-8")
    scheduler_import = "use ranki_core::Scheduler;\n" if legacy else ""

    fsrs = bench / "measure/fsrs.rs"
    replace(
        fsrs,
        "use ranki_core::ReviewAnswer;\n",
        "use ranki_model::Rating;\n" + scheduler_import,
    )
    replace(
        fsrs,
        "pub(super) fn measure(\n"
        "    fixture: &Fixture,\n"
        "    answer: ReviewAnswer,\n"
        "    recorder: &mut Recorder,\n"
        ") -> BenchResult<()> {\n"
        "    let fsrs = FsrsScheduler::new(FsrsPreset::default());\n"
        "    let mut index = 0usize;\n"
        "    let cards = &fixture.cards;\n"
        "    let sink = AtomicI64::new(0);\n",
        "pub(super) fn measure(\n"
        "    fixture: &Fixture,\n"
        "    recorder: &mut Recorder,\n"
        ") -> BenchResult<()> {\n"
        "    let fsrs = FsrsScheduler::new(FsrsPreset::default());\n"
        "    let mut index = 0usize;\n"
        "    let cards = &fixture.cards;\n"
        "    let now = fixture.now;\n"
        "    let created = fixture.created;\n"
        "    let sink = AtomicI64::new(0);\n",
    )
    replace(
        fsrs,
        "        let decision = fsrs.schedule(card, answer);\n",
        "        let decision = fsrs.schedule(card, Rating::Good, now, created);\n",
    )

    storage = bench / "measure/storage.rs"
    replace(
        storage,
        "use ranki_core::ReviewAnswer;\nuse ranki_model::DueCardsQuery;\n",
        "use ranki_model::Rating;\n" + scheduler_import,
    )
    replace(
        storage,
        "pub(super) fn measure(\n"
        "    fixture: &Fixture,\n"
        "    answer: ReviewAnswer,\n"
        "    recorder: &mut Recorder,\n"
        ") -> BenchResult<()> {\n"
        "    measure_open(fixture, recorder)?;\n"
        "    measure_queries(fixture, recorder)?;\n"
        "    measure_review_write(fixture, answer, recorder)\n"
        "}\n",
        "pub(super) fn measure(\n"
        "    fixture: &Fixture,\n"
        "    recorder: &mut Recorder,\n"
        ") -> BenchResult<()> {\n"
        "    measure_open(fixture, recorder)?;\n"
        "    measure_queries(fixture, recorder)?;\n"
        "    measure_review_write(fixture, recorder)\n"
        "}\n",
    )
    replace(
        storage,
        "    recorder.measure(&DUE, || {\n"
        "        let due = store.due_cards(DueCardsQuery::all(REVIEW_COUNT), now)?;\n",
        "    recorder.measure(&DUE, || {\n"
        "        let due = store.due_cards(None, REVIEW_COUNT, now)?;\n",
    )
    replace(
        storage,
        "fn measure_review_write(\n"
        "    fixture: &Fixture,\n"
        "    answer: ReviewAnswer,\n"
        "    recorder: &mut Recorder,\n"
        ") -> BenchResult<()> {\n"
        "    let fsrs = FsrsScheduler::new(FsrsPreset::default());\n"
        "    let mut store = Collection::open(&fixture.collection)?;\n"
        "    let mut index = 0usize;\n"
        "    let cards = &fixture.cards;\n",
        "fn measure_review_write(\n"
        "    fixture: &Fixture,\n"
        "    recorder: &mut Recorder,\n"
        ") -> BenchResult<()> {\n"
        "    let fsrs = FsrsScheduler::new(FsrsPreset::default());\n"
        "    let mut store = Collection::open(&fixture.collection)?;\n"
        "    let mut index = 0usize;\n"
        "    let cards = &fixture.cards;\n"
        "    let now = fixture.now;\n"
        "    let created = fixture.created;\n",
    )
    replace(
        storage,
        "        let decision = fsrs.schedule(&card, answer);\n",
        "        let decision = fsrs.schedule(&card, Rating::Good, now, created);\n",
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
