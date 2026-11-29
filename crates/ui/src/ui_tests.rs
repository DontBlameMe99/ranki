//! Behavior tests for the headless Rune UI. Real SQLite collections keep the
//! store assertions honest; `rune::Runtime` supplies frames, pointers and keys.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use ranki_model::{Id, NewNote, Rating, Settings, StockModelKind, Store};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::{
    Options, SettingsSaver, ThemeChoice,
    app::{
        self, Confirmation, Launch, State, UiAction, View, dispatch,
        display_answer_key,
    },
    browse,
    review::{self, Phase},
};

type Rt = Runtime<State>;

/// Enough time between key presses to clear the review grade debounce.
const STEP: f64 = 0.2;

struct Fixture {
    _dir: tempfile::TempDir,
    rt: Rt,
    deck: Id,
    cards: Vec<Id>,
}

fn seed(count: usize, save_settings: SettingsSaver) -> Result<Fixture, String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = dir.path().join("collection.anki2");
    let mut store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let model = store
        .ensure_model(StockModelKind::Basic)
        .map_err(|error| error.to_string())?;
    let deck = store
        .create_deck("Seeded")
        .map_err(|error| error.to_string())?;
    let mut cards = Vec::new();
    for index in 0..count {
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec![
                format!("Question {index}?"),
                format!("Answer {index}!"),
            ],
            tags: Vec::new(),
        };
        cards.extend(store.add_note(&note).map_err(|error| error.to_string())?);
    }
    let state = State::launch(Launch {
        store: Box::new(store),
        options: Options::default(),
        save_settings,
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
    });
    let rt = runtime(state);
    Ok(Fixture {
        _dir: dir,
        rt,
        deck: deck.id,
        cards,
    })
}

fn runtime(state: State) -> Rt {
    let mut rt =
        Runtime::new(state, app::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.on_key = Some(app::on_key);
    rt.frame(0.0);
    rt
}

fn no_save() -> SettingsSaver {
    Arc::new(|_| Ok(()))
}

fn press(rt: &mut Rt, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(STEP);
}

fn text(rt: &mut Rt, value: &str) {
    press(rt, Key::Text(value.to_owned()), Mods::default());
}

fn click_key(rt: &mut Rt, key: &str) -> Result<(), String> {
    let (x, y) = rt
        .find(key)
        .ok_or_else(|| format!("no element with key {key}"))?;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
    Ok(())
}

fn click_center(rt: &mut Rt, rect: [f32; 4]) {
    let x = rect[0] + rect[2] * 0.5;
    let y = rect[1] + rect[3] * 0.5;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
}

fn click_label(rt: &mut Rt, label: &str) -> Result<(), String> {
    let rect = rt
        .elements()
        .into_iter()
        .find(|element| element.label.as_deref() == Some(label))
        .map(|element| element.rect)
        .ok_or_else(|| format!("no element labelled {label}"))?;
    click_center(rt, rect);
    Ok(())
}

fn field_text(rt: &Rt, label: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|element| element.label.as_deref() == Some(label))
        .and_then(|element| element.text)
}

fn row_count(rt: &Rt, prefix: &str) -> usize {
    rt.elements()
        .iter()
        .filter(|element| {
            !element.exiting
                && element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(prefix))
        })
        .count()
}

fn start_review(f: &mut Fixture) {
    let deck = f.deck;
    f.rt.update(|state, tx| review::start(state, Some(deck), tx));
    f.rt.frame(STEP);
}

#[test]
fn space_and_enter_reveal_and_number_keys_grade_cards() -> Result<(), String> {
    let mut f = seed(4, no_save())?;
    start_review(&mut f);
    assert_eq!(f.rt.state.view, View::Review);
    assert_eq!(f.rt.state.review.session_total, 4);

    let first =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no current card")?;
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    press(&mut f.rt, Key::Text("4".into()), Mods::default());

    let second =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no second card")?;
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);

    let ratings = [
        (Key::Text("3".into()), Rating::Good, second),
        (Key::Text("2".into()), Rating::Hard, f.cards[2]),
        (Key::Text("1".into()), Rating::Again, f.cards[3]),
    ];
    let mut graded = vec![(first, Rating::Easy)];
    for (key, rating, card) in ratings {
        if f.rt.state.review.phase == Phase::Question {
            press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        }
        assert_eq!(f.rt.state.review.phase, Phase::Answer);
        press(&mut f.rt, key, Mods::default());
        graded.push((card, rating));
    }
    let logs =
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?;
    for (card, rating) in graded {
        let log = logs
            .iter()
            .find(|entry| entry.card_id == card)
            .ok_or_else(|| format!("no review log for card {card}"))?;
        assert_eq!(Rating::from_code(log.ease), Some(rating));
    }

    assert_eq!(f.rt.state.review.answered, 4);
    assert_eq!(f.rt.state.review.completed, 1);
    assert_eq!(
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?
            .len(),
        4
    );
    let current =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no card after grading")?;
    assert_ne!(current, first, "Easy removed the first card from the stage");
    Ok(())
}

#[test]
fn a_configured_answer_key_grades_the_card() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    f.rt.update(|state, _| {
        state
            .options
            .study
            .set_answer_key(ranki_model::Rating::Good, "g");
    });
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer, "the answer is up");
    let before = f.rt.state.review.answered;
    press(&mut f.rt, Key::Text("3".to_owned()), Mods::default());
    assert_eq!(
        f.rt.state.review.answered, before,
        "the old default key no longer grades"
    );
    press(&mut f.rt, Key::Text("g".to_owned()), Mods::default());
    assert_eq!(
        f.rt.state.review.answered,
        before.saturating_add(1),
        "the configured key grades Good"
    );
    Ok(())
}

#[test]
fn the_help_sheet_swallows_navigation_keys() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| state.help_open = true);
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Text("d".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::Decks, "d does not navigate");
    assert!(f.rt.state.help_open, "the sheet stays up");
    press(&mut f.rt, Key::Escape, Mods::default());
    assert!(!f.rt.state.help_open, "Escape closes it");
    Ok(())
}

#[test]
fn an_open_confirmation_blocks_grading() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    f.rt.update(|state, _| {
        state.confirmation = Some(Confirmation::Reload);
    });
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.answered, 0,
        "the digit does not reach the card behind the dialog"
    );
    Ok(())
}

#[test]
fn a_stale_collection_blocks_reveal_and_grade() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    f.rt.update(|state, _| state.stale_external = true);
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.phase,
        Phase::Question,
        "space does not reveal and then grade"
    );
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 0);
    Ok(())
}

#[test]
fn a_modifier_plus_answer_key_matches() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    f.rt.update(|state, _| {
        state.options.study.set_answer_key(Rating::Good, "ctrl++");
    });
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    let before = f.rt.state.review.answered;
    // Off macOS a real Ctrl press sets both the primary flag and ctrl.
    let primary = Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    };
    press(&mut f.rt, Key::Command('+'), primary);
    assert_eq!(
        f.rt.state.review.answered,
        before.saturating_add(1),
        "Ctrl and + grade Good"
    );
    assert_eq!(display_answer_key("ctrl++"), String::from("Ctrl++"));
    Ok(())
}

#[test]
fn ctrl_z_restores_the_graded_card_and_counters() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let card_id = f.cards[0];
    start_review(&mut f);
    let before =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|e| e.to_string())?
            .ok_or("no card")?;

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    assert_eq!(f.rt.state.review.completed, 1);
    assert_eq!(
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?
            .len(),
        1
    );
    let graded =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|e| e.to_string())?
            .ok_or("no graded card")?;
    assert_ne!(graded.due, before.due);

    // A character key with the primary modifier pressed arrives as
    // `Key::Command`, as the window sends it.
    press(&mut f.rt, Key::Command('z'), Mods::default());
    let restored =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|e| e.to_string())?
            .ok_or("no restored card")?;
    assert_eq!(restored.due, before.due);
    let history =
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?;
    assert_eq!(history, Vec::new());
    assert_eq!(f.rt.state.review.answered, 0);
    assert_eq!(f.rt.state.review.completed, 0);
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(card_id)
    );
    Ok(())
}

#[test]
fn escape_ends_the_study_session_on_decks() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    start_review(&mut f);
    assert_eq!(f.rt.state.view, View::Review);

    press(&mut f.rt, Key::Escape, Mods::default());
    assert_eq!(f.rt.state.view, View::Decks);
    assert!(f.rt.state.review.current.is_none());
    assert!(f.rt.state.review.queue.is_empty());
    Ok(())
}

#[test]
fn shortcuts_switch_between_decks_browse_add_and_settings() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let cases = [
        ('b', View::Browse),
        ('d', View::Decks),
        ('a', View::AddCard),
        (',', View::Settings),
        ('d', View::Decks),
    ];
    for (key, view) in cases {
        // Browse and Add focus their first field when they open, as the GPUI
        // window did, so the keys must arrive with nothing focused.
        f.rt.update(|_, tx| tx.blur());
        press(&mut f.rt, Key::Text(key.to_string()), Mods::default());
        assert_eq!(f.rt.state.view, view, "shortcut {key}");
    }
    Ok(())
}

#[test]
fn creating_renaming_and_removing_a_deck_through_dialogs() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "decks-create-button")?;
    assert!(f.rt.state.decks_ui.create_open);
    click_label(&mut f.rt, "Deck name")?;
    text(&mut f.rt, "Fresh");
    assert_eq!(f.rt.state.decks_ui.create_edit.text, "Fresh");
    click_key(&mut f.rt, "decks-create-submit")?;
    assert!(!f.rt.state.decks_ui.create_open);
    f.rt.frame(0.5);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    let fresh = decks
        .iter()
        .find(|deck| deck.name == "Fresh")
        .ok_or("created deck missing from store")?;
    let fresh_id = fresh.id;
    assert!(f.rt.find("deck-row-Fresh").is_some());

    click_key(&mut f.rt, &format!("decks-menu-{fresh_id}-trigger"))?;
    click_label(&mut f.rt, "Rename")?;
    assert_eq!(f.rt.state.decks_ui.rename, Some(fresh_id));
    click_label(&mut f.rt, "Deck name")?;
    for _ in 0..f.rt.state.decks_ui.rename_edit.text.len() {
        press(&mut f.rt, Key::Backspace, Mods::default());
    }
    text(&mut f.rt, "Renamed");
    click_key(&mut f.rt, "decks-rename-submit")?;
    f.rt.frame(0.5);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(decks.iter().any(|deck| deck.name == "Renamed"));
    assert!(f.rt.find("deck-row-Renamed").is_some());

    click_key(&mut f.rt, &format!("decks-menu-{fresh_id}-trigger"))?;
    click_label(&mut f.rt, "Remove")?;
    assert!(f.rt.state.confirmation.is_some());
    click_key(&mut f.rt, "confirm-primary")?;
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(!decks.iter().any(|deck| deck.id == fresh_id));
    assert!(f.rt.find("deck-row-Renamed").is_none());
    Ok(())
}

#[test]
fn typing_in_browse_search_filters_rows() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.browse.hits.len(), 2);
    assert_eq!(row_count(&f.rt, "browse-row-"), 2);

    let selected = f.rt.state.browse.selected;
    press(&mut f.rt, Key::Down, Mods::default());
    let down = f.rt.state.browse.selected;
    assert_ne!(down, selected, "Down selects the next card");
    press(&mut f.rt, Key::Up, Mods::default());
    assert_eq!(f.rt.state.browse.selected, selected, "Up restores it");

    click_key(&mut f.rt, "browse-search")?;
    text(&mut f.rt, "Question 1");
    assert_eq!(f.rt.state.browse.search.text, "Question 1");
    let now = f.rt.state.clock + 1.0;
    f.rt.update(|state, _| {
        browse::tick(state, now);
    });
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.browse.hits.len(), 1);
    assert_eq!(row_count(&f.rt, "browse-row-"), 1);
    Ok(())
}
#[test]
fn browse_builds_only_visible_rows_for_large_collections() -> Result<(), String>
{
    let mut f = seed(600, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.browse.hits.len(), 600);
    assert_eq!(
        f.rt.state.browse.error.as_deref(),
        None,
        "loaded rows are not an error"
    );
    let mounted = row_count(&f.rt, "browse-row-");
    assert!(mounted < 120, "mounted card rows: {mounted}");
    assert!(
        f.rt.state.browse.rows.len() < 120,
        "loaded card rows: {}",
        f.rt.state.browse.rows.len()
    );

    let last =
        f.rt.state
            .browse
            .hits
            .last()
            .map(|hit| hit.card_id)
            .ok_or("no browse hits")?;
    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("browse-table"));
    f.rt.frame(STEP);
    assert!(
        f.rt.state.browse.rows.contains_key(&last),
        "the last card was not loaded"
    );
    let mounted = row_count(&f.rt, "browse-row-");
    assert!(mounted < 120, "mounted card rows at the end: {mounted}");
    Ok(())
}
#[test]
fn browse_ten_thousand_cards_stays_virtual() -> Result<(), String> {
    let mut f = seed(10_000, no_save())?;
    let start = Instant::now();
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    let elapsed = start.elapsed();
    assert_eq!(f.rt.state.browse.hits.len(), 10_000);
    let mounted = row_count(&f.rt, "browse-row-");
    let loaded = f.rt.state.browse.rows.len();
    println!(
        "10k browse open: {elapsed:?}, mounted {mounted}, loaded {loaded}"
    );
    assert!(mounted < 120, "mounted card rows: {mounted}");
    assert!(loaded < 120, "loaded card rows: {loaded}");
    Ok(())
}

#[test]
fn ctrl_enter_saves_the_add_card_form() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "A new front");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "A new back");
    assert_eq!(field_text(&f.rt, "Front").as_deref(), Some("A new front"));
    assert_eq!(field_text(&f.rt, "Back").as_deref(), Some("A new back"));

    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("A new front")
            .map_err(|e| e.to_string())?;
    assert_eq!(hits.len(), 1, "the note and its card were written");
    // reset_fields keeps the front/back draft for the next note, as the
    // original form does, so no field-clearing assertion belongs here.
    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    assert!(
        texts.iter().any(|value| value == "Added 1 card"),
        "the save reports what was written"
    );
    Ok(())
}

#[test]
fn picking_a_theme_segment_saves_the_setting() -> Result<(), String> {
    let saved_settings: Arc<Mutex<Vec<Settings>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saver: SettingsSaver = Arc::new({
        let sink = Arc::clone(&saved_settings);
        move |settings| {
            sink.lock()
                .map_err(|error| error.to_string())?
                .push(settings.clone());
            Ok(())
        }
    });
    let mut f = seed(1, saver)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Settings);

    click_label(&mut f.rt, "Light")?;
    assert_eq!(f.rt.state.options.theme, ThemeChoice::Light);
    let values = saved_settings.lock().map_err(|error| error.to_string())?;
    assert_eq!(
        values.last().map(|settings| settings.theme),
        Some(ThemeChoice::Light)
    );
    Ok(())
}

#[test]
fn opening_statistics_fills_the_collection_totals() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::Statistics);
    assert_eq!(f.rt.state.statistics.totals.total_cards, 3);
    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    assert!(texts.iter().any(|value| value == "Total"));
    assert!(texts.iter().any(|value| value == "3"));
    Ok(())
}
