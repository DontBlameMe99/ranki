//! Exam date: the deck row chip and the dialog at phone width.

use super::{
    assert_near, by_key, click_center, click_key, click_label, contains,
    create_collection, descendants, no_save, press, runtime_at, text,
};
use crate::app::Launch;
use crate::app::State;
use crate::components::TOOLTIP_DELAY;
use crate::decks;
use crate::exam;
use crate::settings::widgets::STEPPER_WIDTH;
use ranki_model::ExamPlan;
use rune::Key;
use rune::Mods;
use std::sync::Arc;
use std::sync::Mutex;

fn phone_state() -> (tempfile::TempDir, State, i64) {
    phone_state_with(3)
}

fn phone_state_with(count: usize) -> (tempfile::TempDir, State, i64) {
    let (dir, store, deck, _cards) = create_collection(count).expect("seed");
    let mut options = crate::Options::default();
    options.paths.collection = dir.path().join("collection.anki2");
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    (dir, state, deck)
}

fn plan(deck: i64, days: i64, buffer: u8) -> ExamPlan {
    ExamPlan {
        deck,
        date: exam::local_day(exam::now_secs()).saturating_add(days),
        buffer_days: buffer,
        review_cap: 200,
        created_at: exam::now_secs(),
    }
}

#[test]
fn a_live_plan_draws_a_chip_on_the_deck_row() {
    let (_dir, mut state, deck) = phone_state();
    state
        .store
        .write_exam_plan(&plan(deck, 24, 3))
        .expect("write");
    decks::refresh(&mut state);
    let rt = runtime_at(state, (1280.0, 800.0));

    let chip = by_key(&rt, "exam-chip-Seeded");
    let row = by_key(&rt, "deck-row-Seeded");
    assert!(
        contains(row.rect, chip.rect),
        "the chip sits in the deck row: {:?} in {:?}",
        chip.rect,
        row.rect
    );
    let label = rt
        .elements()
        .into_iter()
        .find(|element| element.text.as_deref() == Some("24d - 1 new/day"))
        .expect("chip label");
    assert!(contains(chip.rect, label.rect));

    let name = rt
        .elements()
        .into_iter()
        .find(|element| element.text.as_deref() == Some("Seeded"))
        .expect("deck name");
    let meta = rt
        .elements()
        .into_iter()
        .find(|element| element.text.as_deref() == Some("3 cards"))
        .expect("deck meta");
    let name_center = name.rect[1] + name.rect[3] / 2.0;
    let chip_center = chip.rect[1] + chip.rect[3] / 2.0;
    assert!(
        (name_center - chip_center).abs() < 4.0,
        "the chip sits on the deck name line: {chip_center} against {name_center}"
    );
    assert!(
        chip.rect[1] + chip.rect[3] <= meta.rect[1],
        "the chip is not on the cards line: {:?} over {:?}",
        chip.rect,
        meta.rect
    );
}

#[test]
fn a_phone_chip_drops_the_pace_and_keeps_the_days() {
    let (_dir, mut state, deck) = phone_state();
    state
        .store
        .write_exam_plan(&plan(deck, 24, 3))
        .expect("write");
    decks::refresh(&mut state);
    let mut rt = runtime_at(state, (390.0, 844.0));
    // The deck table starts below the fold at phone width.
    rt.update(|_, tx| tx.scroll_to_bottom_instant("decks-scroll"));
    rt.frame(0.2);

    let chip = by_key(&rt, "exam-chip-Seeded");
    assert!(contains(by_key(&rt, "deck-row-Seeded").rect, chip.rect));
    let name = rt
        .elements()
        .into_iter()
        .find(|element| element.text.as_deref() == Some("Seeded"))
        .expect("deck name");
    assert!(name.rect[2] > 0.0, "the name keeps its room");
    let text: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|element| contains(chip.rect, element.rect))
        .filter_map(|element| element.text)
        .collect();
    assert_eq!(text, ["24d"], "the phone chip drops the pace");
}

#[test]
fn the_dialog_fits_a_phone_and_previews_the_plan() {
    let (_dir, state, deck) = phone_state();
    let mut rt = runtime_at(state, (390.0, 844.0));
    rt.update(|state, _tx| exam::open(state, deck));
    rt.frame(0.2);

    let modal = by_key(&rt, "exam-modal");
    assert!(modal.rect[2] <= 390.0, "modal width {}", modal.rect[2]);
    assert!(modal.rect[3] <= 844.0, "modal height {}", modal.rect[3]);
    assert!(modal.rect[0] >= 0.0 && modal.rect[1] >= 0.0);

    let save = by_key(&rt, "exam-save");
    assert!(
        contains(modal.rect, save.rect),
        "the save button stays inside the modal: {:?}",
        save.rect
    );
    by_key(&rt, "exam-preview");
    assert!(
        rt.elements()
            .into_iter()
            .any(|element| element.text.as_deref() == Some("Pace")),
        "the preview lists the pace"
    );
}

/// The dialog's only close control is the X in its header.
#[test]
fn the_dialog_closes_from_its_header_x() {
    let (_dir, state, deck) = phone_state();
    let mut rt = runtime_at(state, (390.0, 844.0));
    rt.update(|state, _tx| exam::open(state, deck));
    rt.frame(0.2);

    let close = by_key(&rt, "modal-close");
    assert_eq!(close.help.as_deref(), Some("Close"));
    let modal = by_key(&rt, "exam-modal");
    assert!(
        close.rect[0] > modal.rect[0] + modal.rect[2] * 0.75
            && close.rect[1] < modal.rect[1] + 48.0,
        "the X sits in the modal's top right corner: {:?} in {:?}",
        close.rect,
        modal.rect
    );
    click_key(&mut rt, "modal-close").expect("click the X");
    assert_eq!(rt.state.exam.deck, None, "the X closes the dialog");
}

#[test]
fn the_buffer_field_steps_and_explains_itself() {
    let (_dir, state, deck) = phone_state_with(27);
    let mut rt = runtime_at(state, (390.0, 844.0));
    rt.update(|state, _tx| exam::open(state, deck));
    rt.frame(0.2);

    let field = by_key(&rt, "exam-buffer");
    assert_eq!(rt.state.exam.buffer.value(), Some(3.0));
    let boxed = descendants(&rt, "exam-buffer")
        .into_iter()
        .find(|element| element.role == "textbox")
        .expect("the number field's box");
    assert_near(boxed.rect[2], STEPPER_WIDTH, "the field width");
    let step_up = descendants(&rt, "exam-buffer")
        .into_iter()
        .find(|element| element.key.as_deref() == Some("increment"))
        .expect("a step up button");
    assert!(
        contains(boxed.rect, step_up.rect),
        "the step button sits in the field: {:?} in {:?}",
        step_up.rect,
        boxed.rect
    );
    let before = paced(&rt);
    click_center(&mut rt, step_up.rect);
    assert_eq!(
        rt.state.exam.buffer.value(),
        Some(4.0),
        "the step button adds a day"
    );
    assert!(
        paced(&rt) > before,
        "one fewer day before the exam lifts the pace above {before}"
    );

    let help = field.help.as_deref().unwrap_or_default();
    assert!(
        help.contains("new cards"),
        "the field should explain the buffer, got {help:?}"
    );
    rt.pointer_move(field.rect[0] + 40.0, field.rect[1] + field.rect[3] * 0.5);
    rt.frame(0.05);
    rt.frame(TOOLTIP_DELAY + 0.05);
    let (tip, _) = rt.help_tooltip().expect("a tooltip on the buffer field");
    assert_eq!(tip, help);
}

/// The new cards a day the dialog previews.
fn paced(rt: &super::Rt) -> u32 {
    rt.state
        .exam
        .preview
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map_or(0, |status| status.projection.applied)
}

#[test]
fn an_out_of_range_buffer_stops_the_save() {
    let (_dir, state, deck) = phone_state();
    let mut rt = runtime_at(state, (390.0, 844.0));
    rt.update(|state, _tx| exam::open(state, deck));
    rt.frame(0.2);

    let input = descendants(&rt, "exam-buffer")
        .into_iter()
        .find(|element| element.key.as_deref() == Some("input"))
        .expect("the buffer input");
    click_center(&mut rt, input.rect);
    text(&mut rt, "0");
    assert_eq!(
        rt.state.exam.buffer.text(),
        "30",
        "the typed text outruns the range"
    );
    assert_eq!(rt.state.exam.buffer.value(), Some(3.0));

    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.exam.deck, Some(deck), "the dialog stays open");
    assert_eq!(
        rt.state.exam.error.as_deref(),
        Some("Buffer days must be a whole number from 0 to 14")
    );
    assert_eq!(rt.state.store.exam_plans().expect("plans").len(), 0);
}

#[test]
fn the_calendar_steps_months_and_picks_a_day() {
    let (_dir, state, deck) = phone_state();
    let mut rt = runtime_at(state, (390.0, 844.0));
    rt.update(|state, _tx| exam::open(state, deck));
    rt.frame(0.2);

    let modal = by_key(&rt, "exam-modal").rect;
    let grid = by_key(&rt, "exam-calendar").rect;
    assert!(contains(modal, grid), "the calendar sits in the modal");
    assert!(grid[2] <= modal[2], "the grid fits the modal width");

    let opened = exam::month_of(rt.state.exam.month);
    click_key(&mut rt, "exam-month-next").expect("next month");
    let stepped = exam::month_of(rt.state.exam.month);
    assert!(stepped.first > opened.first, "the header steps forward");
    click_key(&mut rt, "exam-month-prev").expect("previous month");
    assert_eq!(rt.state.exam.month, opened.first);

    let day = stepped.first + 9;
    let key = format!(
        "exam-day-{}",
        exam::date_of(day).expect("date").format("%Y-%m-%d")
    );
    click_key(&mut rt, "exam-month-next").expect("next month");
    click_key(&mut rt, &key).expect("a day cell");
    assert_eq!(rt.state.exam.date, day);
    assert!(rt.state.exam.preview.as_ref().is_some_and(Result::is_ok));
}

#[test]
fn the_deck_menu_crams_by_the_exam_date() {
    let (_dir, mut state, deck) = phone_state();
    state
        .store
        .write_exam_plan(&plan(deck, 24, 3))
        .expect("write");
    state.reload_collection();
    decks::refresh(&mut state);
    let mut rt = runtime_at(state, (1280.0, 800.0));

    click_key(&mut rt, &format!("decks-menu-{deck}-trigger")).expect("menu");
    click_label(&mut rt, "Study by exam date").expect("cram item");

    let cram = rt
        .state
        .decks
        .iter()
        .find(|item| item.name == "Seeded (exam)")
        .expect("the cram deck exists");
    let definition = rt
        .state
        .store
        .filtered_deck(cram.id)
        .expect("read")
        .expect("a filtered deck");
    assert!(!definition.reschedule);
    assert_eq!(
        definition.terms.first().map(|term| term.search.as_str()),
        Some("deck:\"Seeded\" prop:due<=24")
    );
}

#[test]
fn the_closest_parent_plan_sets_the_chip() {
    let (_dir, mut state, deck) = phone_state();
    let _ = deck;
    let root = state.store.create_deck("Fall").expect("root");
    let middle = state.store.create_deck("Fall::Bio").expect("middle");
    let leaf = state.store.create_deck("Fall::Bio::Cells").expect("leaf");
    state
        .store
        .write_exam_plan(&plan(root.id, 60, 3))
        .expect("root plan");
    state
        .store
        .write_exam_plan(&plan(middle.id, 20, 3))
        .expect("middle plan");
    state.reload_collection();
    decks::refresh(&mut state);

    let chip = exam::chip_label(&state, "Fall::Bio::Cells").expect("a chip");
    assert!(
        chip.starts_with("20d"),
        "the closest parent governs, got {chip}"
    );
    assert_eq!(leaf.name, "Fall::Bio::Cells");
}
