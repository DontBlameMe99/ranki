//! Behavior tests for the headless Rune UI. Real SQLite collections keep the
//! store assertions honest; `rune::Runtime` supplies frames, pointers and keys.

use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use ranki_model::{
    BrowseCard, Card, CardQueue, CardType, CardWithNote, Deck, DeckStats,
    DeckSteps, DeckTotals, Id, MathSyntax, NewNote, Note, NoteModel, Rating,
    ReviewDecision, Settings, StockModelKind, Store, StoreError, Timing,
};
use rune::{Color, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

use crate::{
    Options, SettingsSaver, ThemeChoice, add_card,
    app::{
        self, Confirmation, Launch, State, ToastKind, UiAction, View, dispatch,
        display_answer_key,
    },
    browse::{self, QueryResult},
    decks, nav,
    review::{self, Phase},
    theme,
};

type Rt = Runtime<State>;

/// Enough time between key presses to clear the review grade debounce.
const STEP: f64 = 0.2;
const HEATMAP_DAYS: usize = 168;

struct Fixture {
    dir: tempfile::TempDir,
    rt: Rt,
    deck: Id,
    cards: Vec<Id>,
}

type Seed = (tempfile::TempDir, ranki_storage::Collection, Id, Vec<Id>);

#[derive(Clone, Default)]
struct DeckCalls {
    totals: Arc<AtomicUsize>,
    forecast: Arc<AtomicUsize>,
    browse: Arc<AtomicUsize>,
    fail_rows: Arc<AtomicBool>,
}

impl DeckCalls {
    fn totals(&self) -> usize {
        self.totals.load(Ordering::SeqCst)
    }

    fn forecast(&self) -> usize {
        self.forecast.load(Ordering::SeqCst)
    }
    fn browse_queries(&self) -> usize {
        self.browse.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Default)]
struct SessionCalls {
    begin_count: Arc<AtomicUsize>,
    end_count: Arc<AtomicUsize>,
    fail_begin: Arc<AtomicBool>,
}

impl SessionCalls {
    fn begins(&self) -> usize {
        self.begin_count.load(Ordering::SeqCst)
    }

    fn ends(&self) -> usize {
        self.end_count.load(Ordering::SeqCst)
    }
}

struct CountingStore {
    inner: ranki_storage::Collection,
    calls: DeckCalls,
    sessions: SessionCalls,
    fail_rows: Arc<AtomicBool>,
}

impl Store for CountingStore {
    fn begin_session(&self) -> Result<(), StoreError> {
        self.sessions.begin_count.fetch_add(1, Ordering::SeqCst);
        if self.sessions.fail_begin.load(Ordering::SeqCst) {
            return Err(StoreError::Backend("session unavailable".to_owned()));
        }
        self.inner.begin_session()
    }

    fn end_session(&self) {
        self.sessions.end_count.fetch_add(1, Ordering::SeqCst);
        self.inner.end_session();
    }

    fn decks(&self) -> Result<Vec<Deck>, StoreError> {
        self.inner.decks()
    }

    fn create_deck(&mut self, name: &str) -> Result<Deck, StoreError> {
        self.inner.create_deck(name)
    }

    fn find_cards(&self, query: &str) -> Result<Vec<Id>, StoreError> {
        self.inner.find_cards(query)
    }

    fn browse_cards(&self, query: &str) -> Result<Vec<BrowseCard>, StoreError> {
        self.calls.browse.fetch_add(1, Ordering::SeqCst);
        self.inner.browse_cards(query)
    }

    fn models(&self) -> Result<Vec<NoteModel>, StoreError> {
        self.inner.models()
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

    fn max_taken_secs(&self, deck_id: Id) -> Result<u32, StoreError> {
        self.inner.max_taken_secs(deck_id)
    }

    fn last_review_secs(&self, card_id: Id) -> Result<Option<i64>, StoreError> {
        self.inner.last_review_secs(card_id)
    }

    fn undo_review(
        &mut self,
        before: &Card,
        revlog_id: Id,
    ) -> Result<bool, StoreError> {
        self.inner.undo_review(before, revlog_id)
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
    ) -> Result<Vec<CardWithNote>, StoreError> {
        if self.fail_rows.load(Ordering::SeqCst) {
            return Err(StoreError::Backend(String::from("rows unreadable")));
        }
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

    fn apply_review(
        &mut self,
        decision: &ReviewDecision,
    ) -> Result<Id, StoreError> {
        self.inner.apply_review(decision)
    }

    fn stats(
        &self,
        deck_id: Option<Id>,
        now_secs: i64,
    ) -> Result<DeckStats, StoreError> {
        self.inner.stats(deck_id, now_secs)
    }

    fn deck_stats(&self, now_secs: i64) -> Result<DeckTotals, StoreError> {
        self.calls.totals.fetch_add(1, Ordering::SeqCst);
        self.inner.deck_stats(now_secs)
    }

    fn due_forecast(
        &self,
        days: usize,
        now_secs: i64,
    ) -> Result<Vec<usize>, StoreError> {
        self.calls.forecast.fetch_add(1, Ordering::SeqCst);
        self.inner.due_forecast(days, now_secs)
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

fn create_collection(count: usize) -> Result<Seed, String> {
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
    Ok((dir, store, deck.id, cards))
}

fn seed(count: usize, save_settings: SettingsSaver) -> Result<Fixture, String> {
    let (dir, store, deck, cards) = create_collection(count)?;
    let mut options = Options::default();
    options.paths.collection = dir.path().join("collection.anki2");
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings,
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
    });
    let rt = runtime(state);
    Ok(Fixture {
        dir,
        rt,
        deck,
        cards,
    })
}

fn runtime(state: State) -> Rt {
    runtime_at(state, (1280.0, 800.0))
}

fn runtime_at(state: State, viewport: (f32, f32)) -> Rt {
    let mut rt = Runtime::new(state, app::view, viewport, Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.on_key = Some(app::on_key);
    rt.frame(0.0);
    rt
}

fn toast_view(state: &State, cx: &mut rune::Cx<State>) -> rune::El {
    nav::toasts(state, cx)
}

/// A runtime that draws only the toast stack, so any animating frame comes
/// from the toast itself rather than another screen.
fn toast_runtime(
    reduce_motion: bool,
) -> Result<(tempfile::TempDir, Rt), String> {
    let (dir, store, _, _) = create_collection(0)?;
    let options = Options {
        reduce_motion: Some(reduce_motion),
        ..Options::default()
    };
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
    });
    let mut rt =
        Runtime::new(state, toast_view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.frame(0.0);
    rt.update(|state, _tx| {
        state.toast(app::ToastKind::Success, "Saved");
    });
    rt.frame(0.05);
    rt.settle_all();
    Ok((dir, rt))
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

fn expand_browse_decks(rt: &mut Rt) -> Result<(), String> {
    let mut paths = Vec::new();
    for hit in &rt.state.browse.hits {
        let path = hit.deck_path.as_str();
        paths.push(path.to_owned());
        paths.extend(
            path.match_indices("::")
                .map(|(index, _)| path[..index].to_owned()),
        );
    }
    paths.sort();
    paths.dedup();
    paths.sort_by_key(|path| path.matches("::").count());
    for path in paths {
        click_key(rt, &format!("browse-group-{path}"))?;
    }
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

fn scroll_browse_to(rt: &mut Rt, row: usize) {
    let row_f = f32::from(u16::try_from(row).unwrap_or(u16::MAX));
    let y = row_f * 60.0 + 80.0;
    rt.update(|_, tx| tx.scroll_to_y("browse-table", y));
    rt.frame(STEP);
}

const EPS: f32 = 0.01;

fn near(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() <= EPS
}

fn assert_near(actual: f32, expected: f32, what: &str) {
    assert!(
        near(actual, expected),
        "{what}: expected {expected}, got {actual}"
    );
}

fn by_key(rt: &Rt, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element with key {key}"))
}

fn text_element(rt: &Rt, value: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref() == Some(value)
        })
        .unwrap_or_else(|| panic!("no text element {value:?}"))
}

fn contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    let x = inner[0] + inner[2] * 0.5;
    let y = inner[1] + inner[3] * 0.5;
    x >= outer[0]
        && x <= outer[0] + outer[2]
        && y >= outer[1]
        && y <= outer[1] + outer[3]
}

fn text_in(rt: &Rt, value: &str, container: &ElementInfo) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref() == Some(value)
                && contains(container.rect, element.rect)
        })
        .unwrap_or_else(|| panic!("no text {value:?} in {:?}", container.key))
}

fn count_in(rt: &Rt, row: &ElementInfo, value: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref() == Some(value)
                && element
                    .text_style
                    .as_ref()
                    .is_some_and(|style| near(style.size, 15.0))
                && contains(row.rect, element.rect)
        })
        .unwrap_or_else(|| panic!("no count {value:?} in {:?}", row.key))
}

fn style(element: &ElementInfo) -> &rune::ResolvedTextStyle {
    element
        .text_style
        .as_ref()
        .unwrap_or_else(|| panic!("no text style on {:?}", element.text))
}

#[expect(
    clippy::too_many_arguments,
    reason = "one assertion helper reports the four parts of a text style"
)]
fn assert_type(element: &ElementInfo, size: f32, weight: f32, what: &str) {
    let resolved = style(element);
    assert!(
        near(resolved.size, size),
        "{what} size: expected {size}, got {}",
        resolved.size
    );
    assert!(
        near(resolved.weight, weight),
        "{what} weight: expected {weight}, got {}",
        resolved.weight
    );
}

fn assert_tracking(element: &ElementInfo, tracking: f32, what: &str) {
    assert!(
        near(style(element).tracking, tracking),
        "{what} tracking: expected {tracking}, got {}",
        style(element).tracking
    );
}

fn decks_fixture() -> Result<Fixture, String> {
    let mut f = seed(1, no_save())?;
    f.rt.state
        .store
        .create_deck("Parent::Child")
        .map_err(|error| error.to_string())?;

    let seeded =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let mut review = seeded;
    review.card_type = CardType::Review;
    review.queue = CardQueue::Review;
    review.due = 0;
    review.interval = 1;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs()
        .try_into()
        .map_err(|_| "current time does not fit in i64")?;
    f.rt.state
        .store
        .update_card(&review, now)
        .map_err(|error| error.to_string())?;

    f.rt.update(|state, _| {
        state.options.theme = ThemeChoice::Dark;
        state.expanded.insert("Parent".to_owned());
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(0.05);
    Ok(f)
}

fn assert_exact_close(actual: f32, expected: f32, label: &str) {
    assert_near(actual, expected, label);
}

fn assert_color(actual: Color, expected: &str, label: &str) {
    assert_eq!(
        actual.hex(),
        format!("{expected}ff"),
        "{label} has the wrong color"
    );
}

fn large_decks_fixture() -> Result<Fixture, String> {
    let mut f = seed(0, no_save())?;
    for index in 0..400 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("Aaa {index:04}"))
                .map_err(|error| error.to_string())?;
    }
    for index in 0..10 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("000 Parent::Child {index:02}"))
                .map_err(|error| error.to_string())?;
    }
    let _ =
        f.rt.state
            .store
            .create_deck("Zzz Parent")
            .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);
    Ok(f)
}

fn start_review(f: &mut Fixture) {
    let deck = f.deck;
    f.rt.update(|state, tx| review::start(state, Some(deck), tx));
    f.rt.frame(STEP);
}

fn counting_seed(
    count: usize,
) -> Result<(Fixture, DeckCalls, SessionCalls), String> {
    counting_seed_with(count, false)
}

fn counting_seed_with(
    count: usize,
    fail_begin: bool,
) -> Result<(Fixture, DeckCalls, SessionCalls), String> {
    let (dir, store, deck, cards) = create_collection(count)?;
    let calls = DeckCalls::default();
    let sessions = SessionCalls {
        fail_begin: Arc::new(AtomicBool::new(fail_begin)),
        ..SessionCalls::default()
    };
    let state = State::launch(Launch {
        store: Box::new(CountingStore {
            inner: store,
            calls: calls.clone(),
            sessions: sessions.clone(),
            fail_rows: Arc::clone(&calls.fail_rows),
        }),
        options: Options::default(),
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
    });
    let rt = runtime(state);
    Ok((
        Fixture {
            dir,
            rt,
            deck,
            cards,
        },
        calls,
        sessions,
    ))
}

#[test]
fn next_deck_uses_one_batch_query_and_matches_per_deck_stats()
-> Result<(), String> {
    let (mut f, calls, _sessions) = counting_seed(1)?;
    let parent =
        f.rt.state
            .store
            .create_deck("Parent")
            .map_err(|error| error.to_string())?;
    let child =
        f.rt.state
            .store
            .create_deck("Parent::Child")
            .map_err(|error| error.to_string())?;
    let model_id = f.rt.state.models[0].id;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id,
            deck_id: child.id,
            fields: vec!["Child?".to_owned(), "Child!".to_owned()],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());

    let seeded = f.deck;
    let decks = f.rt.state.decks.clone();
    let find = |id| {
        decks
            .iter()
            .find(|deck| deck.id == id)
            .cloned()
            .ok_or_else(|| format!("missing deck {id}"))
    };
    f.rt.state.decks = vec![find(seeded)?, find(parent.id)?, find(child.id)?];
    f.rt.state.selected = Some(seeded);

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs()
        .try_into()
        .map_err(|_| "current time does not fit in i64")?;
    let expected = f.rt.state.decks.iter().find_map(|deck| {
        if f.rt.state.selected == Some(deck.id) {
            return None;
        }
        let counts = f.rt.state.store.stats(Some(deck.id), now).ok()?;
        let due = counts
            .new_cards
            .saturating_add(counts.learning_cards)
            .saturating_add(counts.review_cards);
        (due > 0).then_some(deck.id)
    });

    let before = calls.totals();
    f.rt.update(review::next_deck);
    assert_eq!(
        calls.totals(),
        before + 1,
        "next_deck should use a single batch query"
    );
    assert_eq!(f.rt.state.selected, expected);
    assert_eq!(f.rt.state.selected, Some(parent.id));
    Ok(())
}
#[test]
fn grading_invalidates_deck_stats_until_decks_is_shown() -> Result<(), String> {
    let (mut f, calls, _) = counting_seed(4)?;
    start_review(&mut f);
    let totals = calls.totals();
    let forecast = calls.forecast();
    assert!(!f.rt.state.decks_ui.stale);

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("3".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    assert!(f.rt.state.decks_ui.stale);
    assert_eq!(calls.totals(), totals, "grading recomputed deck stats");
    assert_eq!(
        calls.forecast(),
        forecast,
        "grading recomputed the forecast"
    );

    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(0.05);
    assert_eq!(calls.totals(), totals + 1);
    assert_eq!(calls.forecast(), forecast + 1);
    assert!(!f.rt.state.decks_ui.stale);
    Ok(())
}

#[test]
fn returning_to_decks_after_midnight_refreshes_counts() -> Result<(), String> {
    let (mut f, calls, _) = counting_seed(1)?;
    f.rt.frame(0.05);
    let totals = calls.totals();
    f.rt.state.decks_ui.today -= 1;

    f.rt.update(|state, tx| state.goto(View::Review, tx));
    f.rt.frame(0.05);
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(0.05);

    assert_eq!(calls.totals(), totals + 1);
    assert_ne!(f.rt.state.decks_ui.today, -1);
    Ok(())
}

#[test]
fn returning_to_a_fresh_decks_screen_keeps_its_counts() -> Result<(), String> {
    let (mut f, calls, _) = counting_seed(1)?;
    f.rt.frame(0.05);
    let totals = calls.totals();
    assert!(!f.rt.state.decks_ui.stale);
    f.rt.update(|state, tx| state.goto(View::Review, tx));
    f.rt.frame(0.05);
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(0.05);
    assert_eq!(calls.totals(), totals);
    assert!(!f.rt.state.decks_ui.stale);
    Ok(())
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
fn study_session_opens_once_and_grades_reuse_it() -> Result<(), String> {
    let (mut f, _calls, sessions) = counting_seed(2)?;
    let deck = f.deck;
    f.rt.update(|state, tx| {
        review::start(state, Some(deck), tx);
        review::start(state, Some(deck), tx);
    });
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Review);
    assert_eq!(sessions.begins(), 1, "repeated starts reuse the session");
    assert_eq!(sessions.ends(), 0);

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("1".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    assert_eq!(f.rt.state.review.pending.len(), 1);
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 0, "a learning repeat keeps the session");
    Ok(())
}

#[test]
fn summary_and_end_release_the_store_session() -> Result<(), String> {
    let (mut f, _calls, sessions) = counting_seed(1)?;
    start_review(&mut f);
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 0);

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    assert!(f.rt.state.review.current.is_none());
    assert_eq!(sessions.ends(), 1, "the summary releases the session");
    assert!(!f.rt.state.review.session_open);

    f.rt.update(|state, tx| dispatch(state, UiAction::EndSession, tx));
    assert_eq!(f.rt.state.view, View::Decks);
    assert_eq!(sessions.ends(), 1, "end does not release it twice");
    Ok(())
}

#[test]
fn undo_from_summary_reopens_the_store_session() -> Result<(), String> {
    let (mut f, _calls, sessions) = counting_seed(1)?;
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 1);

    press(&mut f.rt, Key::Command('z'), Mods::default());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(f.cards[0])
    );
    assert!(f.rt.state.review.session_open);
    assert_eq!(sessions.begins(), 2);
    assert_eq!(sessions.ends(), 1);
    Ok(())
}

#[test]
fn failed_begin_keeps_the_app_out_of_review() -> Result<(), String> {
    let (mut f, _calls, sessions) = counting_seed_with(1, true)?;
    let deck = f.deck;
    f.rt.update(|state, tx| review::start(state, Some(deck), tx));
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Decks);
    assert!(!f.rt.state.review.session_open);
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 0);
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Error
            && toast.text.contains("Could not open study session")
    }));
    Ok(())
}

#[test]
fn confirmed_reload_releases_the_store_session() -> Result<(), String> {
    let (mut f, _calls, sessions) = counting_seed(1)?;
    start_review(&mut f);
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 0);

    f.rt.update(|state, tx| dispatch(state, UiAction::Reload, tx));
    assert!(f.rt.state.confirmation.is_some());
    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    assert_eq!(f.rt.state.view, View::Decks);
    assert_eq!(sessions.ends(), 1);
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
fn clicking_the_nav_divider_toggles_the_rail_width() -> Result<(), String> {
    let f = seed(0, no_save())?;
    let mut rt = f.rt;
    let rail_width = |rt: &Rt| {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("nav-rail"))
            .map(|element| element.rect[2])
            .ok_or_else(|| "no nav rail".to_owned())
    };

    assert_eq!(rt.state.options.ui_state.nav_width, None);
    click_key(&mut rt, "nav-divider")?;
    assert_eq!(
        rt.state.options.ui_state.nav_width,
        Some(theme::NAV_WIDTH_MIN)
    );
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, theme::NAV_WIDTH_MIN);
    click_key(&mut rt, "nav-divider")?;
    assert_eq!(rt.state.options.ui_state.nav_width, Some(theme::NAV_WIDTH));
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, theme::NAV_WIDTH);

    let (x, y) = rt.find("nav-divider").ok_or("no nav divider")?;
    rt.pointer_down(x, y);
    rt.pointer_move(x + 24.0, y);
    rt.pointer_up(x + 24.0, y);
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, theme::NAV_WIDTH + 24.0);

    let wide = theme::NAV_WIDTH + 24.0;
    let (x, y) = rt.find("nav-divider").ok_or("no nav divider")?;
    rt.pointer_down(x, y);
    rt.pointer_move(x + theme::NAV_WIDTH_MIN - wide, y);
    rt.pointer_up(x + theme::NAV_WIDTH_MIN - wide, y);
    rt.frame(1.0);
    assert_eq!(
        rt.state.options.ui_state.nav_width,
        Some(theme::NAV_WIDTH_MIN)
    );
    click_key(&mut rt, "nav-divider")?;
    assert_eq!(rt.state.options.ui_state.nav_width, Some(wide));
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, wide);

    // Four points of travel stays inside Rune's click slop.
    let (x, y) = rt.find("nav-divider").ok_or("no nav divider")?;
    rt.pointer_down(x, y);
    rt.pointer_move(x + 4.0, y);
    rt.pointer_up(x + 4.0, y);
    rt.frame(1.0);
    assert_eq!(rt.state.options.ui_state.nav_width, Some(wide));
    assert_eq!(rail_width(&rt)?, wide);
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
fn switching_screens_does_not_fade() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.set_system_reduced_motion(false);
    f.rt.key(KeyEvent {
        key: Key::Text("b".to_owned()),
        mods: Mods::default(),
    });
    f.rt.frame(0.0);

    assert_eq!(f.rt.state.view, View::Browse);
    let browse =
        f.rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("browse-search"))
            .ok_or("browse search did not mount")?;
    assert_eq!(browse.opacity, 1.0, "the new screen appears at once");
    assert!(
        f.rt.elements()
            .into_iter()
            .all(|element| element.key.as_deref() != Some("decks-search")),
        "the old screen leaves in the same frame"
    );
    Ok(())
}

#[test]
fn revealing_the_answer_fades_in_without_moving_text() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.set_system_reduced_motion(false);
    start_review(&mut f);

    let question_rect = |rt: &Rt| -> Result<[f32; 4], String> {
        rt.elements()
            .into_iter()
            .find(|element| {
                element.text.as_deref() == Some("Question 0?")
                    && !element.path.contains("review-answer")
            })
            .map(|element| element.rect)
            .ok_or_else(|| String::from("stage question did not mount"))
    };
    f.rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    f.rt.frame(0.02);
    assert_eq!(f.rt.state.review.phase, Phase::Answer);

    let early = question_rect(&f.rt)?;
    let answer =
        f.rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("review-answer"))
            .ok_or("answer group did not mount")?;
    assert!(
        answer.opacity > 0.0 && answer.opacity < 1.0,
        "the answer fades in"
    );
    assert!(
        !f.rt.elements().into_iter().any(|element| element.exiting),
        "the question and reveal button leave in the same frame"
    );

    f.rt.frame(STEP);
    assert_eq!(early, question_rect(&f.rt)?, "the question text stays put");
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
fn browse_card_menus_open_from_the_row_and_actions_button() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id = f.rt.state.browse.selected.ok_or("no selected card")?;

    let menu_button = format!("browse-menu-{id}");
    click_key(&mut f.rt, &menu_button)?;
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-edit").is_some(),
        "three-dot renders the card menu"
    );

    press(&mut f.rt, Key::Escape, Mods::default());
    assert!(
        f.rt.find("browse-edit").is_none(),
        "Escape closes the card menu"
    );

    let (x, y) =
        f.rt.find(&format!("browse-question-{id}"))
            .ok_or("no card question")?;
    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-edit").is_some(),
        "right click renders the card menu"
    );
    click_key(&mut f.rt, "browse-remove")?;
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveCard { id: removed, .. }) if removed == id
        ),
        "the right-click menu acts on the card"
    );
    Ok(())
}

#[test]
fn typing_in_browse_search_filters_rows() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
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
    let mut hits = f.rt.state.browse.hits.len();
    for _ in 0..40 {
        let now = f.rt.state.clock + 0.05;
        f.rt.update(|state, tx| {
            browse::tick(state, now, tx);
        });
        f.rt.frame(0.05);
        hits = f.rt.state.browse.hits.len();
        if hits == 1 {
            break;
        }
    }
    assert_eq!(hits, 1, "the debounced query commits its result");
    expand_browse_decks(&mut f.rt)?;
    assert_eq!(row_count(&f.rt, "browse-row-"), 1);
    Ok(())
}

#[test]
fn browse_decks_start_collapsed_and_expand_on_click() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert!(
        f.rt.state.browse.expanded.is_empty(),
        "decks start collapsed"
    );
    assert_eq!(
        row_count(&f.rt, "browse-row-"),
        0,
        "cards are hidden by default"
    );
    assert!(f.rt.find("browse-group-Seeded").is_some());

    click_key(&mut f.rt, "browse-group-Seeded")?;
    assert!(f.rt.state.browse.expanded.contains("Seeded"));
    assert_eq!(row_count(&f.rt, "browse-row-"), 2);
    Ok(())
}

#[test]
fn browse_async_tick_commits_a_worker_result() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, tx| dispatch(state, UiAction::ClearBrowseSearch, tx));
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 1");
    });
    let generation = f.rt.state.browse.generation;
    let modified = f.rt.state.collection_modified;
    let matches =
        f.rt.state
            .store
            .browse_cards("Question 1")
            .map_err(|error| error.to_string())?;
    let card_id = matches[0].card_id;
    assert!(f.rt.state.browse.loading, "the edit is shown as loading");
    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation,
            query: String::from("Question 1"),
            modified,
            result: Ok(matches),
        },
    );
    let now = f.rt.state.clock;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(f.rt.state.browse.hits.len(), 1);
    assert_eq!(f.rt.state.browse.selected, Some(card_id));
    assert!(f.rt.state.browse.rows.contains_key(&card_id));
    assert_eq!(f.rt.state.browse.query.as_deref(), Some("Question 1"));
    assert_eq!(f.rt.state.browse.modified, Some(modified));
    assert!(!f.rt.state.browse.loading);
    assert_eq!(f.rt.state.browse.error, None);
    Ok(())
}

#[test]
fn browse_async_tick_drops_a_stale_generation() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    let original = f.rt.state.browse.hits.len();
    f.rt.update(|state, tx| dispatch(state, UiAction::ClearBrowseSearch, tx));
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 1");
    });
    let generation = f.rt.state.browse.generation;
    let modified = f.rt.state.collection_modified;
    let matches =
        f.rt.state
            .store
            .browse_cards("Question 1")
            .map_err(|error| error.to_string())?;
    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation: generation.saturating_sub(1),
            query: String::from("Question 1"),
            modified,
            result: Ok(matches.clone()),
        },
    );
    let now = f.rt.state.clock;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(
        f.rt.state.browse.hits.len(),
        original,
        "stale result ignored"
    );
    assert!(f.rt.state.browse.loading, "the newer query still loads");

    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation,
            query: String::from("Question 1"),
            modified,
            result: Ok(matches),
        },
    );
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(f.rt.state.browse.hits.len(), 1);
    assert!(!f.rt.state.browse.loading);
    Ok(())
}

#[test]
fn browse_async_tick_reports_a_worker_query_error() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert!(f.rt.state.browse.expanded.is_empty());
    f.rt.update(|state, tx| dispatch(state, UiAction::ClearBrowseSearch, tx));
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 1");
    });
    let generation = f.rt.state.browse.generation;
    let modified = f.rt.state.collection_modified;
    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation,
            query: String::from("Question 1"),
            modified,
            result: Err(String::from("collection unreadable")),
        },
    );
    let now = f.rt.state.clock;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(
        f.rt.state.browse.error.as_deref(),
        Some("Could not search cards: collection unreadable")
    );
    assert!(f.rt.state.browse.hits.is_empty());
    assert!(f.rt.state.browse.entries.is_empty());
    assert!(f.rt.state.browse.rows.is_empty());
    assert!(f.rt.state.browse.expanded.is_empty());
    assert_eq!(f.rt.state.browse.selected, None);
    assert_eq!(f.rt.state.browse.query, None);
    assert!(!f.rt.state.browse.loading);
    Ok(())
}

fn browse_collapse_fixture() -> Result<Fixture, String> {
    let mut f = seed(1, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    let child =
        f.rt.state
            .store
            .create_deck("Seeded::Child")
            .map_err(|error| error.to_string())?;
    let below =
        f.rt.state
            .store
            .create_deck("Zulu")
            .map_err(|error| error.to_string())?;
    for deck in [child.id, below.id] {
        for index in 0..2 {
            let note = NewNote {
                model_id: model.id,
                deck_id: deck,
                fields: vec![
                    format!("Card {index} in {deck}?"),
                    String::from("Answer"),
                ],
                tags: Vec::new(),
            };
            let _ =
                f.rt.state
                    .store
                    .add_note(&note)
                    .map_err(|error| error.to_string())?;
        }
    }
    f.rt.update(|state, tx| {
        state.reload_collection();
        state.goto(View::Browse, tx);
    });
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    f.rt.frame(STEP);
    Ok(f)
}

#[test]
fn closing_a_browse_deck_fades_its_cards_while_the_next_deck_rises()
-> Result<(), String> {
    let mut f = browse_collapse_fixture()?;
    let card =
        f.rt.state
            .browse
            .hits
            .iter()
            .filter(|hit| hit.deck_path == "Seeded::Child")
            .map(|hit| hit.card_id)
            .nth(1)
            .ok_or("no card in the child deck")?;
    let card_key = format!("browse-row-{card}");
    let card_y = by_key(&f.rt, &card_key).rect[1];
    let below_y = by_key(&f.rt, "browse-group-Zulu").rect[1];

    click_key(&mut f.rt, "browse-group-Seeded")?;

    let exiting =
        f.rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(card_key.as_str()))
            .ok_or("the closing card is gone before its fade")?;
    assert!(exiting.exiting, "the closing card is not fading");
    assert!(
        exiting.opacity > 0.0 && exiting.opacity < 1.0,
        "the closing card should be partway through its fade"
    );
    assert!(
        exiting.rect[1] < card_y,
        "the closing card should rise toward its deck header"
    );
    let rising = by_key(&f.rt, "browse-group-Zulu").rect[1];
    assert!(
        rising < below_y - 10.0,
        "the next deck should rise while cards are still fading"
    );

    for _ in 0..4 {
        f.rt.frame(0.05);
    }
    assert!(
        !f.rt.elements().iter().any(|element| {
            element.exiting
                && element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("browse-row-"))
        }),
        "card exits should finish in about a quarter second"
    );
    let settled = by_key(&f.rt, "browse-group-Zulu").rect[1];
    assert!(
        settled < below_y - 150.0,
        "the next deck should have nearly reached the closed header"
    );
    Ok(())
}

#[test]
fn browse_async_tick_dispatches_once_and_not_outside_browse()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    let before = f.rt.state.browse.dispatches;
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 1");
    });
    let now = f.rt.state.clock + 1.0;
    f.rt.update(|state, tx| {
        assert!(!browse::tick(state, now, tx));
    });
    assert_eq!(f.rt.state.browse.dispatches, before, "no query off-screen");

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.browse.dispatches, before,
        "refresh stays synchronous"
    );
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 0");
    });
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(f.rt.state.browse.dispatches, before + 1);
    Ok(())
}
#[test]
fn browse_hidden_screen_does_not_commit_worker_result() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    let original = f.rt.state.browse.hits.len();
    f.rt.update(|state, tx| dispatch(state, UiAction::ClearBrowseSearch, tx));
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 1");
    });
    let generation = f.rt.state.browse.generation;
    let modified = f.rt.state.collection_modified;
    let matches =
        f.rt.state
            .store
            .browse_cards("Question 1")
            .map_err(|error| error.to_string())?;
    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation,
            query: String::from("Question 1"),
            modified,
            result: Ok(matches),
        },
    );
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    let now = f.rt.state.clock + 1.0;
    f.rt.update(|state, tx| {
        assert!(!browse::tick(state, now, tx));
    });
    assert_eq!(
        f.rt.state.browse.hits.len(),
        original,
        "a hidden screen does not commit the result"
    );
    assert!(f.rt.state.browse.loading, "the result stays pending");
    Ok(())
}

#[test]
fn browse_in_flight_query_keeps_requesting_wakes() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 1");
    });
    let generation = f.rt.state.browse.generation;
    f.rt.frame(0.0);
    assert_eq!(f.rt.state.browse.dispatches, 1);
    let first =
        f.rt.wake_deadline()
            .expect("a dispatched query arms a wake");

    f.rt.update(|state, _| {
        browse::queue_result(
            state,
            QueryResult {
                generation: generation.wrapping_add(1),
                query: String::from("Question 1"),
                modified: state.collection_modified,
                result: Ok(Vec::new()),
            },
        );
    });
    f.rt.frame(0.5);
    assert_eq!(f.rt.state.browse.dispatches, 1, "no duplicate dispatch");
    let next = f.rt.wake_deadline().expect("in-flight query keeps waking");
    assert!(next > first, "wake re-armed: {first} -> {next}");
    assert!(
        next <= f.rt.state.clock + 0.1,
        "wake follows the current poll: {next}"
    );
    Ok(())
}
#[test]
fn browse_builds_only_visible_rows_for_large_collections() -> Result<(), String>
{
    let mut f = seed(600, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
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
    let table = by_key(&f.rt, "browse-table");
    let header = by_key(&f.rt, "browse-header");
    assert_close(
        header.rect[1],
        table.rect[1],
        "sticky header y after scroll",
    );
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
    expand_browse_decks(&mut f.rt)?;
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
fn browse_style_matches_the_design_tokens() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;

    let title = by_key(&f.rt, "browse-title");
    let title_style =
        title.text_style.ok_or("browse-title has no text style")?;
    assert_exact_close(title_style.size, 28.0, "title size");
    assert_exact_close(title_style.weight, 700.0, "title weight");
    assert_exact_close(title_style.tracking, -0.28, "title tracking");

    let search = by_key(&f.rt, "browse-search");
    assert_exact_close(search.rect[3], 48.0, "search height");
    assert_exact_close(search.radius, 14.0, "search radius");
    assert_color(search.fill, "#1e1e2e", "search fill");

    let table = by_key(&f.rt, "browse-table");
    assert_color(table.fill, "#1e1e2e", "table fill");
    assert_exact_close(table.radius, 20.0, "table radius");
    let border = table.border_color.ok_or("browse-table has no border")?;
    assert_color(border, "#313244", "table border");

    let header = by_key(&f.rt, "browse-header");
    assert_color(header.fill, "#11111b", "header fill");
    assert_exact_close(header.rect[3], 44.0, "header height");

    let group =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("browse-group-"))
            })
            .ok_or("no browse group row")?;
    assert_exact_close(group.rect[3], 60.0, "group row height");

    let ids =
        f.rt.state
            .browse
            .hits
            .iter()
            .map(|hit| hit.card_id)
            .collect::<Vec<_>>();
    let selected = f.rt.state.browse.selected.ok_or("no selected card")?;
    let question = by_key(&f.rt, &format!("browse-question-{selected}"));
    let question_style = question
        .text_style
        .ok_or("browse-question has no text style")?;
    assert_exact_close(question_style.size, 14.0, "question size");
    assert_exact_close(question_style.weight, 400.0, "question weight");
    assert_exact_close(
        question_style.line_height,
        19.6,
        "question line height",
    );

    let selected_due = by_key(&f.rt, &format!("browse-due-{selected}"));
    let selected_color = selected_due
        .text_color
        .ok_or("selected due has no text color")?;
    assert_color(selected_color, "#cba6f7", "selected due");
    let other = ids
        .iter()
        .copied()
        .find(|id| *id != selected)
        .ok_or("no unselected card")?;
    let other_due = by_key(&f.rt, &format!("browse-due-{other}"));
    let other_color = other_due
        .text_color
        .ok_or("unselected due has no text color")?;
    assert_color(other_color, "#cdd6f4", "unselected due");
    Ok(())
}

#[test]
fn browse_shows_every_matching_card_without_a_footer() -> Result<(), String> {
    let count = 32;
    let mut f = seed(count, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;

    assert_eq!(f.rt.state.browse.hits.len(), count);
    assert_eq!(
        f.rt.state.browse.entries.len(),
        count + 1,
        "one group plus every matching card"
    );
    assert!(row_count(&f.rt, "browse-row-") <= count);
    assert!(row_count(&f.rt, "browse-question-") <= count);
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
        "the last card is not reachable by scrolling"
    );
    for element in f.rt.elements() {
        if let Some(value) = element.text {
            assert!(
                !value.contains("Showing"),
                "browse still shows a count footer: {value}"
            );
            assert!(
                !value.contains("Show all"),
                "browse still offers a limited view: {value}"
            );
        }
    }
    Ok(())
}

#[test]
fn browse_question_keeps_the_full_text() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let question = format!("Long question {}", "x".repeat(240));
    assert!(question.len() > 200);
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![question.clone(), String::from("Answer")],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    let card_id = *cards.first().ok_or("new note has no card")?;

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;

    let element = by_key(&f.rt, &format!("browse-question-{card_id}"));
    assert_eq!(element.text.as_deref(), Some(question.as_str()));
    let preview = by_key(&f.rt, "browse-preview-front");
    assert!(preview.wrap, "long preview text wraps");
    Ok(())
}

#[test]
fn browse_preview_typesets_math() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    app::setup(&mut f.rt.state, Arc::new(|| {}));
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let question = r"Area \(\frac{1}{2}\) here";
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![question.to_owned(), String::from("Answer")],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    let card_id = *cards.first().ok_or("new note has no card")?;

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    f.rt.update(|state, _| state.browse.selected = Some(card_id));
    f.rt.frame(STEP);

    let front = by_key(&f.rt, "browse-preview-front");
    assert!(
        !front.text.as_deref().unwrap_or("").contains('\\'),
        "browse preview still shows raw TeX"
    );
    let math = by_key(&f.rt, "browse-preview-front-math-0");
    assert!(
        math.text.is_none(),
        "browse preview draws math instead of source glyphs"
    );
    assert!(
        math.rect[2] > 0.0 && math.rect[3] > 0.0,
        "typeset math has no drawn size"
    );
    Ok(())
}

/// Right edge of one typeset expression and of the line it is drawn on.
struct MathEdge {
    key: String,
    right: f32,
    limit: f32,
}

/// Every typeset expression the preview draws for one wide equation.
fn preview_math_edges(viewport: (f32, f32)) -> Result<Vec<MathEdge>, String> {
    let mut f = seed(1, no_save())?;
    app::setup(&mut f.rt.state, Arc::new(|| {}));
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let answer = r"\[f(-x) = -2(-x)^3 + (-x) - 1 = 2x^3 + x - 1\]";
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![String::from("Symmetry?"), answer.to_owned()],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    let card_id = *cards.first().ok_or("new note has no card")?;
    let mut rt = runtime_at(f.rt.state, viewport);

    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;
    rt.update(|state, _| state.browse.selected = Some(card_id));
    rt.frame(STEP);

    let elements = rt.elements();
    let lines = elements
        .iter()
        .map(|element| (element.path.as_str(), element.rect))
        .collect::<Vec<_>>();
    let mut edges = Vec::new();
    let mut checked = 0usize;
    for element in &elements {
        let Some(key) = element.key.as_deref() else {
            continue;
        };
        if !key.starts_with("browse-preview-back-math") {
            continue;
        }
        let line = element
            .path
            .rsplit_once('/')
            .and_then(|(path, _)| {
                lines.iter().find(|(other, _)| *other == path)
            })
            .map(|(_, rect)| *rect)
            .ok_or_else(|| format!("no laid-out line for {key}"))?;
        assert!(element.rect[3] > 0.0, "{key} drew nothing");
        edges.push(MathEdge {
            key: key.to_owned(),
            right: element.rect[0] + element.rect[2],
            limit: line[0] + line[2],
        });
        checked = checked.saturating_add(1);
    }
    assert!(checked > 0, "the preview draws no math to fit");
    Ok(edges)
}

#[test]
fn browse_preview_keeps_wide_math_inside_its_line() -> Result<(), String> {
    for viewport in [(1280.0, 800.0), (390.0, 844.0)] {
        for edge in preview_math_edges(viewport)? {
            assert!(
                edge.right <= edge.limit + 0.5,
                "{} runs {} pt past the field edge at {viewport:?}: right {}, limit {}",
                edge.key,
                edge.right - edge.limit,
                edge.right,
                edge.limit
            );
        }
    }
    Ok(())
}

/// Whether no drawn element sits below `path`.
fn is_leaf(path: &str, drawn: &[ElementInfo]) -> bool {
    let prefix = format!("{path}/");
    !drawn.iter().any(|other| other.path.starts_with(&prefix))
}

/// The add-card preview draws the body a card draws, so its math is typeset
/// and a long equation shrinks instead of running out of the panel it is in.
#[test]
fn add_preview_typesets_math_inside_its_panel() -> Result<(), String> {
    for viewport in [(1280.0, 800.0), (390.0, 844.0), (320.0, 640.0)] {
        let mut f = seed(1, no_save())?;
        app::setup(&mut f.rt.state, Arc::new(|| {}));
        let mut rt = runtime_at(f.rt.state, viewport);
        rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        rt.frame(STEP);
        text(&mut rt, r"\[f(-x) = -2(-x)^3 + (-x) - 1 = 2x^3 + x - 1\]");
        rt.frame(STEP);

        let panel = by_key(&rt, "add-preview");
        let prefix = format!("{}/", panel.path);
        let drawn = rt
            .elements()
            .into_iter()
            .filter(|element| !element.exiting)
            .filter(|element| {
                element.path == panel.path || element.path.starts_with(&prefix)
            })
            .collect::<Vec<_>>();
        let math = drawn
            .iter()
            .filter(|element| is_leaf(&element.path, &drawn))
            .filter(|element| element.text.is_none() && element.rect[3] > 4.0)
            .max_by(|a, b| a.rect[2].total_cmp(&b.rect[2]))
            .ok_or("the add preview draws no typeset math")?;
        let (line_path, _) = math
            .path
            .rsplit_once('/')
            .ok_or("the typeset math has no line")?;
        let line = drawn
            .iter()
            .find(|element| element.path == line_path)
            .ok_or("the typeset math's line is not drawn")?;
        let right = math.rect[0] + math.rect[2];
        let limit = line.rect[0] + line.rect[2];
        assert!(
            right <= limit + 0.5,
            "{:?}: the equation runs {} pt past its line: right {right}, \
             limit {limit}",
            viewport,
            right - limit
        );
        assert!(
            drawn.iter().all(|element| element
                .text
                .as_deref()
                .is_none_or(|text| !text.contains('^'))),
            "{viewport:?}: the add preview draws math source glyphs instead \
             of the expression"
        );
    }
    Ok(())
}

#[test]
fn browse_header_stacks_and_table_fills_mobile_width() -> Result<(), String> {
    let f = seed(2, no_save())?;
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);

    let search = by_key(&rt, "browse-search");
    let title = by_key(&rt, "browse-title");
    let table = by_key(&rt, "browse-table");
    assert!(
        search.rect[2] <= 358.0 + EPS,
        "mobile search is wider than the page: {}",
        search.rect[2]
    );
    assert!(
        search.rect[1] >= title.rect[1] + title.rect[3],
        "search is not below the title: title bottom {}, search top {}",
        title.rect[1] + title.rect[3],
        search.rect[1]
    );
    assert_exact_close(table.rect[2], 358.0, "mobile table width");
    let selected = rt.state.browse.selected.ok_or("no selected card")?;
    let preview = by_key(&rt, &format!("browse-detail-{selected}"));
    assert!(
        preview.rect[3] > 220.0,
        "stacked preview sizes to its content: {}",
        preview.rect[3]
    );
    assert!(
        preview.rect[3] <= 716.0 + EPS,
        "stacked preview stays within the viewport: {}",
        preview.rect[3]
    );
    Ok(())
}

#[test]
fn browse_phone_rows_fit_inside_the_table() -> Result<(), String> {
    let f = seed(2, no_save())?;
    let mut rt = runtime_at(f.rt.state, (320.0, 568.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;

    let table = by_key(&rt, "browse-table");
    let menu = rt
        .elements()
        .into_iter()
        .find(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("browse-menu-"))
        })
        .ok_or("no card action button is mounted")?;
    let id = menu
        .key
        .as_deref()
        .and_then(|key| key.strip_prefix("browse-menu-"))
        .ok_or("card action button has no card id")?;
    let question = by_key(&rt, &format!("browse-question-{id}"));

    assert!(
        question.rect[2] >= 0.4 * table.rect[2] - EPS,
        "card name gets only {} of {} pt: {}",
        question.rect[2],
        table.rect[2],
        0.4 * table.rect[2]
    );
    assert!(
        menu.rect[0] >= table.rect[0] - EPS,
        "card action starts left of the table: {}",
        menu.rect[0]
    );
    assert!(
        menu.rect[0] + menu.rect[2] <= table.rect[0] + table.rect[2] + EPS,
        "card action overflows the table: {}",
        menu.rect[0] + menu.rect[2]
    );
    assert!(
        rt.find("browse-cards-header").is_none(),
        "phone layout still shows the CARDS column"
    );
    for element in rt.elements() {
        let Some(key) = element.key.as_deref() else {
            continue;
        };
        if !key.starts_with("browse-") {
            continue;
        }
        assert!(
            element.rect[0] + element.rect[2] <= 320.0 + EPS,
            "{key} extends past the viewport: {}",
            element.rect[0] + element.rect[2]
        );
    }
    Ok(())
}

#[test]
fn browse_phone_keeps_the_preview_on_screen_at_568() -> Result<(), String> {
    let f = seed(2, no_save())?;
    let mut rt = runtime_at(f.rt.state, (320.0, 568.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;

    let selected = rt.state.browse.selected.ok_or("no selected card")?;
    let preview = by_key(&rt, &format!("browse-detail-{selected}"));
    assert!(
        preview.rect[1] + preview.rect[3] <= 568.0 - 56.0,
        "the preview is below the phone nav at 320x568: {}",
        preview.rect[1] + preview.rect[3]
    );
    Ok(())
}

#[test]
fn browse_preview_keeps_a_usable_height_on_short_phones() -> Result<(), String>
{
    let f = seed(2, no_save())?;
    let mut rt = runtime_at(f.rt.state, (320.0, 480.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;

    let selected = rt.state.browse.selected.ok_or("no selected card")?;
    let preview = by_key(&rt, &format!("browse-detail-{selected}"));
    assert!(
        preview.rect[3] >= 160.0 - EPS,
        "phone preview collapses to {} pt",
        preview.rect[3]
    );
    Ok(())
}

#[test]
fn browse_short_phone_wheel_over_table_scrolls_the_page() -> Result<(), String>
{
    let f = seed(2, no_save())?;
    let mut rt = runtime_at(f.rt.state, (320.0, 480.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;

    let selected = rt.state.browse.selected.ok_or("no selected card")?;
    let preview_key = format!("browse-detail-{selected}");
    let table = by_key(&rt, "browse-table");
    let before = by_key(&rt, &preview_key).rect[1];
    let x = table.rect[0] + table.rect[2] * 0.5;
    let y = table.rect[1] + 20.0;

    rt.wheel(x, y, -400.0);
    for _ in 0..10 {
        rt.frame(STEP);
    }

    let after = by_key(&rt, &preview_key).rect[1];
    assert!(
        after < before - 40.0,
        "wheel over the table left the preview at {after} (was {before})"
    );
    Ok(())
}

#[test]
fn browse_uses_the_saved_nav_width() -> Result<(), String> {
    let f = seed(2, no_save())?;
    let mut state = f.rt.state;
    state.options.ui_state.nav_width = Some(280.0);
    let mut rt = runtime_at(state, (1280.0, 800.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);

    let table = by_key(&rt, "browse-table");
    assert_exact_close(table.rect[0], 312.0, "table x with 280pt rail");
    assert_exact_close(table.rect[2], 572.0, "table width with 280pt rail");
    Ok(())
}

fn assert_nested_browse_text_width(
    viewport: (f32, f32),
    table_width: f32,
) -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let _ =
        f.rt.state
            .store
            .create_deck("Narrow")
            .map_err(|error| error.to_string())?;
    let child =
        f.rt.state
            .store
            .create_deck("Narrow::Child")
            .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id,
            deck_id: child.id,
            fields: vec![
                String::from("Nested question?"),
                String::from("Answer"),
            ],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;

    let mut rt = runtime_at(f.rt.state, viewport);
    rt.update(|state, tx| {
        state.reload_collection();
        state.goto(View::Browse, tx);
    });
    rt.frame(STEP);
    assert_close(
        by_key(&rt, "browse-table").rect[2],
        table_width,
        "nested browse table width",
    );
    expand_browse_decks(&mut rt)?;
    let name = rt
        .elements()
        .into_iter()
        .find(|element| {
            element.key.as_deref() == Some("browse-group-name-Narrow::Child")
        })
        .ok_or("nested deck name is not mounted")?;
    assert!(name.rect[2] > 0.0, "nested deck name has no width");
    let question = rt
        .elements()
        .into_iter()
        .find(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("browse-question-"))
        })
        .ok_or("card question is not mounted")?;
    assert!(question.rect[2] > 0.0, "card question has no width");
    Ok(())
}

#[test]
fn browse_keeps_narrow_row_text_readable() -> Result<(), String> {
    assert_nested_browse_text_width((390.0, 844.0), 358.0)?;
    assert_nested_browse_text_width((320.0, 640.0), 288.0)
}

#[test]
fn browse_row_cache_evicts_old_rows_across_many_windows() -> Result<(), String>
{
    let mut f = seed(600, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let ids =
        f.rt.state
            .browse
            .hits
            .iter()
            .map(|hit| hit.card_id)
            .collect::<Vec<_>>();

    for row in [80, 160, 240, 320, 400, 480, 560] {
        scroll_browse_to(&mut f.rt, row);
        let state = &f.rt.state;
        assert!(
            state.browse.rows.len() <= 80,
            "cached rows at {row}: {}",
            state.browse.rows.len()
        );
        assert!(
            !state.browse.rows.contains_key(&ids[40]),
            "row 40 survives the window at {row}"
        );
        // The seeded collection has one deck group before its cards.
        let visible_ids = state
            .browse
            .visible
            .clone()
            .filter_map(|index| ids.get(index.checked_sub(1)?).copied())
            .collect::<Vec<_>>();
        assert!(!visible_ids.is_empty(), "no visible card row at {row}");
        assert!(
            visible_ids
                .iter()
                .all(|id| state.browse.rows.contains_key(id)),
            "a visible row at {row} has no cached data"
        );
    }

    for row in [320, 160, 20] {
        scroll_browse_to(&mut f.rt, row);
        let state = &f.rt.state;
        assert!(
            state.browse.rows.contains_key(&ids[row]),
            "row {row} is missing after scrolling back"
        );
        assert!(
            !state.browse.rows.contains_key(&ids[560]),
            "row 560 survives scrolling back to {row}"
        );
    }
    Ok(())
}

#[test]
fn browse_row_cache_keeps_the_selected_card_and_its_preview()
-> Result<(), String> {
    let mut f = seed(600, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let first = f.rt.state.browse.hits[0].card_id;
    assert_eq!(f.rt.state.browse.selected, Some(first));

    scroll_browse_to(&mut f.rt, 400);
    let state = &f.rt.state;
    assert!(
        state.browse.visible.start > 200,
        "the table did not scroll away from the selection"
    );
    assert!(state.browse.rows.contains_key(&first));
    assert!(
        !state
            .browse
            .rows
            .contains_key(&f.rt.state.browse.hits[100].card_id)
    );
    assert_eq!(state.browse.error, None);
    let detail = by_key(&f.rt, &format!("browse-detail-{first}"));
    text_in(&f.rt, "Question 0?", &detail);

    press(&mut f.rt, Key::Down, Mods::default());
    let moved = f.rt.state.browse.selected.ok_or("no card selected")?;
    assert_ne!(moved, first, "Down did not move keyboard selection");
    assert!(
        f.rt.state.browse.rows.contains_key(&moved),
        "the new keyboard selection was not loaded"
    );
    Ok(())
}

#[test]
fn browse_row_cache_keeps_an_open_menu_card() -> Result<(), String> {
    let mut f = seed(600, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let first = f.rt.state.browse.hits[0].card_id;
    click_key(&mut f.rt, &format!("browse-menu-{first}"))?;
    assert_eq!(f.rt.state.browse.menu_id(), Some(first));

    scroll_browse_to(&mut f.rt, 400);
    let state = &f.rt.state;
    assert!(state.browse.visible.start > 200);
    assert_eq!(state.browse.menu_id(), Some(first));
    assert!(state.browse.rows.contains_key(&first));
    assert!(
        !state
            .browse
            .rows
            .contains_key(&state.browse.hits[100].card_id)
    );
    Ok(())
}

#[test]
fn browse_row_cache_keeps_rows_when_a_window_fails_to_load()
-> Result<(), String> {
    let (mut f, calls, _sessions) = counting_seed(600)?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let first = f.rt.state.browse.hits[0].card_id;
    let cached = f.rt.state.browse.rows.len();
    calls.fail_rows.store(true, Ordering::SeqCst);

    scroll_browse_to(&mut f.rt, 400);
    let state = &f.rt.state;
    assert_eq!(
        state.browse.error.as_deref(),
        Some("Could not load some cards")
    );
    assert!(
        state.browse.rows.contains_key(&first),
        "a failed load evicted cached rows"
    );
    assert_eq!(state.browse.rows.len(), cached);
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
fn opening_add_card_starts_one_session() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 1, "opening the form starts a session");
    assert_eq!(sessions.ends(), 0, "the form holds the session open");
    assert_eq!(f.rt.state.view, View::AddCard);
    Ok(())
}

#[test]
fn editing_a_note_starts_a_session() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::AddCard);
    assert_eq!(sessions.begins(), 1, "editing starts one session");
    assert_eq!(sessions.ends(), 0);
    Ok(())
}

#[test]
fn cancel_and_navigation_end_the_add_card_session() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 1);

    f.rt.update(|state, tx| dispatch(state, UiAction::CancelAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.ends(), 1, "cancel ends the session");
    assert_ne!(f.rt.state.view, View::AddCard);

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 2, "reopening starts a new session");
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenBrowse, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.ends(), 2, "navigation ends the session");
    assert_eq!(f.rt.state.view, View::Browse);
    Ok(())
}

#[test]
fn saving_a_new_note_ends_the_session_without_hidden_refreshes()
-> Result<(), String> {
    let (mut f, calls, sessions) = counting_seed(1)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Session note");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "Session back");

    let totals = calls.totals();
    let forecast = calls.forecast();
    let browse = calls.browse_queries();
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 1, "a successful save ends the session");
    assert_eq!(calls.totals(), totals, "save recomputed hidden deck counts");
    assert_eq!(calls.forecast(), forecast, "save recomputed the forecast");
    assert_eq!(calls.browse_queries(), browse, "save queried hidden browse");
    assert!(f.rt.state.decks_ui.stale, "decks wait until they are shown");
    assert!(
        f.rt.state.browse.query.is_none(),
        "browse waits until it is shown"
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("Session note")
            .map_err(|error| error.to_string())?;
    assert_eq!(hits.len(), 1, "the note was saved");
    Ok(())
}

#[test]
fn saving_an_edit_ends_the_session_and_refreshes_browse() -> Result<(), String>
{
    let (mut f, calls, sessions) = counting_seed(1)?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let card_id = card.id;
    let note_id = card.note_id;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Edited front");

    let browse = calls.browse_queries();
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    assert_eq!(sessions.ends(), 1, "saving an edit ends the session");
    assert_eq!(f.rt.state.view, View::Browse);
    assert_eq!(
        calls.browse_queries(),
        browse + 1,
        "visible browse refreshes"
    );
    Ok(())
}

#[test]
fn a_failed_session_begin_keeps_the_form_usable() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed_with(1, true)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(sessions.begins(), 1);
    assert_eq!(sessions.ends(), 0, "no session was started to end");
    assert!(
        f.rt.state.toasts.iter().any(|toast| {
            toast.kind == ToastKind::Error && toast.text.contains("session")
        }),
        "the failed begin is reported"
    );

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "Per call note");
    click_key(&mut f.rt, "add-field-1")?;
    text(&mut f.rt, "Per call back");
    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    let hits =
        f.rt.state
            .store
            .browse_cards("Per call note")
            .map_err(|error| error.to_string())?;
    assert_eq!(hits.len(), 1, "the form still saves per call");
    assert_eq!(sessions.ends(), 0);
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
fn settings_keeps_the_navigation_shell() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    let rail = by_key(&f.rt, "nav-rail");
    let scroll = by_key(&f.rt, "settings-scroll");
    assert!(
        scroll.rect[0] >= rail.rect[0] + rail.rect[2],
        "settings overlaps the nav rail"
    );

    let mut mobile = runtime_at(f.rt.state, (390.0, 844.0));
    mobile.frame(STEP);
    let bar = by_key(&mobile, "mobile-nav");
    let scroll = by_key(&mobile, "settings-scroll");
    assert!(
        scroll.rect[1] + scroll.rect[3] <= bar.rect[1] + EPS,
        "settings overlaps the mobile tab bar"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test covers one save and restore cycle end to end"
)]
fn every_window_change_is_saved_once_and_restored() -> Result<(), String> {
    let writes: Arc<Mutex<Vec<Settings>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&writes);
    let saver: SettingsSaver = Arc::new(move |settings| {
        sink.lock()
            .map_err(|error| error.to_string())?
            .push(settings.clone());
        Ok(())
    });
    let mut f = seed(1, saver)?;
    let deck = f.deck;
    assert!(
        writes.lock().map_err(|error| error.to_string())?.is_empty(),
        "launch must not overwrite the saved state"
    );

    f.rt.update(|state, _tx| {
        state.options.theme = ThemeChoice::Light;
        state.options.reduce_motion = Some(true);
        state.options.sync.auto = false;
        state.decks_ui.search = rune::TextEdit::new("deck needle");
        state.browse.search = rune::TextEdit::new("card needle");
        state.browse.selected = Some(deck);
        state.browse.expanded.insert("group".into());
        state.nav.set_expanded_width(Some(222.0));
        state.add.restore_draft(&ranki_model::AddCardUi {
            deck: Some(deck),
            model_index: 1,
            fields: vec![String::from("front")],
            tags: String::from("tag"),
            deck_filter: String::from("filter"),
            tag_chips: vec![String::from("chip")],
            color_hex: String::from("#fff"),
        });
    });
    f.rt.frame(STEP);

    let values = writes.lock().map_err(|error| error.to_string())?;
    assert_eq!(values.len(), 1, "one frame saves all changes together");
    let snapshot = values
        .last()
        .cloned()
        .ok_or_else(|| String::from("no save"))?;
    drop(values);

    assert_eq!(snapshot.theme, ThemeChoice::Light);
    assert_eq!(snapshot.reduce_motion, Some(true));
    assert!(!snapshot.sync.auto);
    assert_eq!(snapshot.ui_state.theme, Some(ThemeChoice::Light));
    assert_eq!(
        snapshot.ui_state.motion,
        Some(ranki_model::MotionChoice::Reduce)
    );
    assert_eq!(snapshot.ui_state.sync_auto, Some(false));
    assert_eq!(snapshot.ui_state.deck_query, "deck needle");
    assert_eq!(snapshot.ui_state.browse_query, "card needle");
    assert_eq!(snapshot.ui_state.browse_selected, Some(deck));
    assert_eq!(snapshot.ui_state.browse_expanded, ["group"]);
    assert_eq!(snapshot.ui_state.nav_expanded_width, Some(222.0));
    assert_eq!(snapshot.ui_state.add_card.fields, ["front"]);

    f.rt.frame(STEP);
    assert_eq!(
        writes.lock().map_err(|error| error.to_string())?.len(),
        1,
        "an unchanged frame does not write again"
    );

    let (dir, store, _, _) = create_collection(0)?;
    let mut config = ranki_model::Config::default();
    snapshot.ui_state.apply_to_config(&mut config);
    let mut options =
        ranki_model::Settings::resolve(&config, snapshot.paths.clone());
    options.ui_state = snapshot.ui_state.clone();
    let mut restored = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
    });
    assert_eq!(restored.options.theme, ThemeChoice::Light);
    assert_eq!(restored.options.reduce_motion, Some(true));
    assert!(!restored.options.sync.auto);
    assert_eq!(restored.decks_ui.search.text, "deck needle");
    assert_eq!(restored.browse.search.text, "card needle");
    assert_eq!(restored.browse.selected, Some(deck));
    assert!(restored.browse.expanded.contains("group"));
    assert_eq!(restored.nav.expanded_width(), Some(222.0));
    assert_eq!(restored.add.draft().fields, ["front"]);
    add_card::refresh(&mut restored);
    assert_eq!(restored.add.draft().model_index, 1);
    drop(dir);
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

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test walks the header and summary in layout order"
)]
fn decks_header_and_summary_match_the_redesign() -> Result<(), String> {
    let f = decks_fixture()?;
    let colors = f.rt.state.colors();

    let title =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.role == "text"
                    && element.text.as_deref() == Some("Decks")
                    && element
                        .text_style
                        .as_ref()
                        .is_some_and(|style| near(style.size, 28.0))
            })
            .ok_or("no Decks header title")?;
    assert_type(&title, 28.0, 700.0, "header title");
    assert_tracking(&title, -0.28, "header title");

    for (key, label) in [
        ("decks-import", "Import deck"),
        ("decks-create-button", "Create deck"),
    ] {
        let button = by_key(&f.rt, key);
        assert_near(button.rect[3], 44.0, &format!("{key} height"));
        assert_near(button.radius, 12.0, &format!("{key} radius"));
        assert_eq!(button.fill, colors.surface0, "{key} fill");
        assert_eq!(button.border_color, Some(colors.surface0), "{key} border");
        assert_type(&text_in(&f.rt, label, &button), 14.0, 500.0, label);
    }

    let search = by_key(&f.rt, "decks-search");
    let shell_path = search
        .path
        .rsplit_once('/')
        .map(|(path, _)| path.to_owned())
        .ok_or("no search shell path")?;
    let shell =
        f.rt.elements()
            .into_iter()
            .find(|element| element.path == shell_path)
            .ok_or("no search shell")?;
    assert!(
        near(shell.inset[0], 12.0),
        "search shell left inset: {:?}",
        shell.inset
    );
    assert!(
        near(search.inset[2], 0.0),
        "search right inset: {:?}",
        search.inset
    );

    let study_all = by_key(&f.rt, "decks-study-all");
    assert_near(study_all.rect[3], 56.0, "study all height");
    assert_near(study_all.radius, 28.0, "study all radius");
    assert_eq!(study_all.fill, colors.mauve, "study all fill");
    assert_type(
        &text_in(&f.rt, "Study", &study_all),
        16.0,
        600.0,
        "Study label",
    );

    assert_type(&text_element(&f.rt, "De today"), 15.0, 400.0, "due label");
    let totals = f.rt.state.decks_ui.totals;
    let due = totals.new_cards + totals.learning_cards + totals.review_cards;
    let due_text = due.to_string();
    let big =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.role == "text"
                    && element.text.as_deref() == Some(due_text.as_str())
                    && element
                        .text_style
                        .as_ref()
                        .is_some_and(|style| near(style.size, 72.0))
            })
            .ok_or("no big due count")?;
    assert_type(&big, 72.0, 700.0, "big due count");
    assert!(
        near(style(&big).line_height, 72.0),
        "big due count line height: expected 72, got {}",
        style(&big).line_height
    );

    assert_type(
        &text_element(&f.rt, "Next 7 days"),
        18.0,
        600.0,
        "forecast title",
    );
    let pill_text =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| text.ends_with(" due"))
            })
            .ok_or("no forecast pill text")?;
    assert_type(&pill_text, 13.0, 600.0, "forecast pill");
    let pill =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                near(element.radius, 12.0)
                    && element.fill == colors.surface0
                    && contains(element.rect, pill_text.rect)
            })
            .ok_or("no forecast pill")?;
    assert_near(pill.radius, 12.0, "forecast pill radius");
    assert_eq!(pill.fill, colors.surface0, "forecast pill fill");
    Ok(())
}

#[test]
fn decks_table_and_rows_match_the_redesign() -> Result<(), String> {
    let f = decks_fixture()?;
    let colors = f.rt.state.colors();

    let table = by_key(&f.rt, "decks-table");
    assert_eq!(table.fill, colors.base, "table fill");
    assert_near(table.radius, 20.0, "table radius");

    let new_header = text_element(&f.rt, "NEW");
    assert_tracking(&new_header, 0.72, "NEW header");
    let header =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.fill == colors.crust
                    && near(element.rect[3], 48.0)
                    && contains(element.rect, new_header.rect)
            })
            .ok_or("no table header row")?;
    assert_eq!(header.fill, colors.crust, "header row fill");
    assert_near(header.rect[3], 48.0, "header row height");

    let root = by_key(&f.rt, "deck-row-Seeded");
    assert_near(root.rect[3], 68.0, "root row height");
    let tile =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                near(element.rect[2], 36.0)
                    && near(element.rect[3], 36.0)
                    && near(element.radius, 10.0)
                    && contains(root.rect, element.rect)
            })
            .ok_or("no root deck tile")?;
    assert_near(tile.rect[2], 36.0, "root tile width");
    assert_near(tile.rect[3], 36.0, "root tile height");
    assert_near(tile.radius, 10.0, "root tile radius");

    let study = by_key(&f.rt, "decks-study-Seeded");
    assert!(contains(root.rect, study.rect), "Study button in root row");
    assert_near(study.rect[3], 44.0, "Study button height");
    assert_near(study.radius, 12.0, "Study button radius");
    assert_eq!(study.fill, colors.mauve, "Study button fill");

    let menu =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref().is_some_and(|key| {
                    key.starts_with("decks-menu-") && key.ends_with("-trigger")
                }) && contains(root.rect, element.rect)
            })
            .ok_or("no root deck menu trigger")?;
    assert_near(menu.rect[2], 44.0, "menu trigger width");
    assert_near(menu.rect[3], 44.0, "menu trigger height");
    assert_near(menu.radius, 10.0, "menu trigger radius");
    let dots = text_in(&f.rt, "•••", &menu);
    assert_eq!(dots.text.as_deref(), Some("•••"));
    assert_type(&dots, 11.0, 400.0, "menu dots");
    assert_tracking(&dots, 2.0, "menu dots");

    let child = by_key(&f.rt, "deck-row-Parent::Child");
    assert_near(child.rect[3], 56.0, "child row height");
    assert_eq!(child.fill, colors.mantle, "child row fill");

    let parent = by_key(&f.rt, "deck-row-Parent");
    assert!(f.rt.state.expanded.contains("Parent"));
    assert_eq!(parent.fill, colors.surface0, "expanded parent row fill");
    Ok(())
}

#[test]
fn deck_count_cells_track_due_state() -> Result<(), String> {
    let f = decks_fixture()?;
    let colors = f.rt.state.colors();

    let positive = count_in(&f.rt, &by_key(&f.rt, "deck-row-Seeded"), "1");
    assert_type(&positive, 15.0, 700.0, "positive review count");
    assert_eq!(
        positive.text_color,
        Some(colors.green),
        "positive count ink"
    );

    let zero = count_in(&f.rt, &by_key(&f.rt, "deck-row-Parent::Child"), "0");
    assert_type(&zero, 15.0, 600.0, "zero count");
    assert_eq!(zero.text_color, Some(colors.overlay), "zero count ink");
    Ok(())
}

fn decks_fixture_with_long_nested_deck() -> Result<Fixture, String> {
    let mut f = decks_fixture()?;
    let long_deck =
        f.rt.state
            .store
            .create_deck("Parent::this_is_a_very_long_nested_deck_name")
            .map_err(|error| error.to_string())?;
    let mut card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    card.deck_id = long_deck.id;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs()
        .try_into()
        .map_err(|_| "current time does not fit in i64")?;
    f.rt.state
        .store
        .update_card(&card, now)
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    Ok(f)
}

#[test]
fn decks_phone_table_hides_queue_columns() -> Result<(), String> {
    let mut f = decks_fixture_with_long_nested_deck()?;
    let state = f.rt.state;
    f.rt = runtime_at_size(state, (390.0, 844.0));
    f.rt.frame(0.05);

    let table = by_key(&f.rt, "decks-table");
    let _ = text_in(&f.rt, "DECK", &table);
    let header_texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && contains(table.rect, element.rect)
                    && element.role == "text"
            })
            .filter_map(|element| element.text)
            .collect();
    for label in ["NEW", "LEARNING", "REVIEW"] {
        assert!(
            !header_texts.iter().any(|text| text == label),
            "compact table shows {label} header"
        );
    }

    for row in f.rt.elements().into_iter().filter(|element| {
        !element.exiting
            && element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("deck-row-"))
    }) {
        let texts: Vec<String> =
            f.rt.elements()
                .into_iter()
                .filter(|element| {
                    !element.exiting
                        && contains(row.rect, element.rect)
                        && element.role == "text"
                })
                .filter_map(|element| element.text)
                .collect();
        assert!(
            !texts.iter().any(|text| text == "0" || text == "1"),
            "compact card row {:?} shows queue counts: {texts:?}",
            row.key
        );
    }
    let study = by_key(
        &f.rt,
        "decks-study-Parent::this_is_a_very_long_nested_deck_name",
    );
    let name =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "text"
                    && element.text.as_deref().is_some_and(|text| {
                        text.starts_with("this_is_a_very_long")
                    })
            })
            .ok_or("no long nested deck label")?;
    assert!(
        name.rect[0] + name.rect[2] <= study.rect[0] + 1.0,
        "long nested name ends at {}, study starts at {}",
        name.rect[0] + name.rect[2],
        study.rect[0]
    );
    Ok(())
}

fn progress_is_moving(
    setting: Option<bool>,
    system: bool,
) -> Result<bool, String> {
    let mut f = seed(4, no_save())?;
    f.rt.set_system_reduced_motion(system);
    f.rt.frame(0.0);
    f.rt.update(|state, _| state.options.reduce_motion = setting);
    f.rt.frame(0.0);
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    f.rt.key(KeyEvent {
        key: Key::Text("4".into()),
        mods: Mods::default(),
    });
    f.rt.frame(0.0);
    f.rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("review-progress-fill"))
        .map(|element| element.moving)
        .ok_or_else(|| "no progress fill".to_owned())
}

#[test]
fn reduce_motion_setting_controls_animation_for_the_whole_frame()
-> Result<(), String> {
    assert!(
        !progress_is_moving(Some(true), false)?,
        "Reduce overrides a full system"
    );
    assert!(
        progress_is_moving(Some(false), true)?,
        "Full overrides a reduced system"
    );
    assert!(!progress_is_moving(None, true)?, "System follows reduced");
    assert!(progress_is_moving(None, false)?, "System follows full");
    Ok(())
}

const STAT_TOLERANCE: f32 = 1.0;

fn statistics_fixture(count: usize) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    f.rt.state.options.paths.collection = f.dir.path().join("collection.anki2");
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    f.rt.frame(0.8);
    assert_eq!(f.rt.state.view, View::Statistics, "t opens statistics");
    Ok(f)
}

fn runtime_at_size(state: State, viewport: (f32, f32)) -> Rt {
    let mut rt = Runtime::new(state, app::view, viewport, Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.on_key = Some(app::on_key);
    rt.frame(0.0);
    rt
}

fn statistics_fixture_at(
    count: usize,
    viewport: (f32, f32),
) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at_size(state, viewport);
    f.rt.state.options.paths.collection = f.dir.path().join("collection.anki2");
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    f.rt.frame(0.8);
    assert_eq!(f.rt.state.view, View::Statistics, "t opens statistics");
    Ok(f)
}

fn stats_elements(rt: &Rt) -> Vec<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .collect()
}

fn stats_element(rt: &Rt, key: &str) -> rune::ElementInfo {
    stats_elements(rt)
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element with key {key}"))
}

fn stats_descendants(
    rt: &Rt,
    parent: &rune::ElementInfo,
) -> Vec<rune::ElementInfo> {
    let prefix = format!("{}/", parent.path);
    stats_elements(rt)
        .into_iter()
        .filter(|element| element.path.starts_with(&prefix))
        .collect()
}

fn assert_close(actual: f32, expected: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= STAT_TOLERANCE,
        "{label}: expected {expected} +/- {STAT_TOLERANCE}, got {actual}"
    );
}

fn assert_fill(color: rune::Color, expected: &str, label: &str) {
    assert_eq!(color.hex(), expected, "{label} fill");
}

fn assert_border(color: Option<rune::Color>, expected: &str, label: &str) {
    assert_eq!(
        color.map(rune::Color::hex).as_deref(),
        Some(expected),
        "{label} border"
    );
}

#[test]
fn t_key_opens_statistics_with_real_totals() -> Result<(), String> {
    let f = statistics_fixture(5)?;
    assert_eq!(f.rt.state.statistics.totals.total_cards, 5);
    let texts: Vec<String> = stats_elements(&f.rt)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(texts.iter().any(|value| value == "Total"));
    assert!(texts.iter().any(|value| value == "5"));
    Ok(())
}

#[test]
fn statistics_title_is_keyed_and_uses_the_spec_size() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let title = stats_element(&f.rt, "stats-page-title");
    let text = stats_descendants(&f.rt, &title)
        .into_iter()
        .find(|element| element.text.as_deref() == Some("Statistics"));
    assert!(text.is_some(), "the title group contains its text");
    let title_text = text.expect("checked above");
    assert_eq!(title_text.text.as_deref(), Some("Statistics"));
    let style = title_text
        .text_style
        .expect("title text has a resolved style");
    assert_close(style.size, 28.0, "title size");
    Ok(())
}

#[test]
fn statistics_cards_match_the_spec_geometry_and_palette() -> Result<(), String>
{
    let f = statistics_fixture(1)?;
    for key in [
        "stats-card-activity",
        "stats-card-forecast",
        "stats-card-cards",
    ] {
        let card = stats_element(&f.rt, key);
        assert_close(card.rect[0], 264.0, &format!("{key} x"));
        assert_close(card.rect[2], 984.0, &format!("{key} width"));
        assert_close(card.radius, 20.0, &format!("{key} radius"));
        assert_fill(card.fill, "#1e1e2eff", key);
        assert_border(card.border_color, "#313244ff", key);
    }
    Ok(())
}

#[test]
fn statistics_heatmap_has_168_keyed_cells_with_spec_spacing()
-> Result<(), String> {
    let f = statistics_fixture(1)?;
    stats_element(&f.rt, "statistics-heatmap-grid");
    let cells: Vec<rune::ElementInfo> = stats_elements(&f.rt)
        .into_iter()
        .filter(|element| {
            element.key.as_deref().is_some_and(|key| {
                key.strip_prefix("statistics-heatmap-")
                    .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
            })
        })
        .collect();
    assert_eq!(cells.len(), 168, "24 weeks of 7 days");
    let mut unique = HashSet::new();
    for cell in &cells {
        unique.insert(cell.key.as_deref());
    }
    assert_eq!(unique.len(), 168, "every heatmap key is distinct");

    let mut rects = Vec::with_capacity(168);
    for index in 0..168 {
        let cell = stats_element(&f.rt, &format!("statistics-heatmap-{index}"));
        assert_close(cell.rect[2], 28.0, &format!("cell {index} width"));
        assert_close(cell.rect[3], 28.0, &format!("cell {index} height"));
        assert_close(cell.radius, 7.0, &format!("cell {index} radius"));
        rects.push(cell.rect);
    }
    for (index, current) in rects.iter().enumerate() {
        let below = index + 1;
        if below < rects.len() && below % 7 != 0 {
            assert_close(
                rects[below][1] - (current[1] + current[3]),
                6.0,
                &format!("cell {index} vertical gap"),
            );
        }
        let right = index + 7;
        if right < rects.len() {
            assert_close(
                rects[right][0] - (current[0] + current[2]),
                6.0,
                &format!("cell {index} horizontal gap"),
            );
        }
    }
    Ok(())
}

#[test]
fn statistics_legend_swatches_match_the_spec_size() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    for index in 0..5 {
        let swatch =
            stats_element(&f.rt, &format!("stats-legend-swatch-{index}"));
        assert_close(swatch.rect[2], 14.0, &format!("swatch {index} width"));
        assert_close(swatch.rect[3], 14.0, &format!("swatch {index} height"));
        assert_close(swatch.radius, 4.0, &format!("swatch {index} radius"));
    }
    Ok(())
}

#[test]
fn statistics_kpis_are_keyed_in_vertical_order() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let keys = ["stats-kpi-streak", "stats-kpi-accuracy", "stats-kpi-time"];
    let ys: Vec<f32> = keys
        .iter()
        .map(|key| stats_element(&f.rt, key).rect[1])
        .collect();
    assert_eq!(ys.len(), 3);
    assert!(ys[0] + STAT_TOLERANCE < ys[1], "streak above accuracy");
    assert!(ys[1] + STAT_TOLERANCE < ys[2], "accuracy above time");

    Ok(())
}

#[test]
fn statistics_forecast_matches_the_spec_geometry() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let bars = stats_element(&f.rt, "stats-forecast-bars");
    assert_close(bars.rect[3], 240.0, "forecast bars height");
    for index in 0..14 {
        let bar = stats_element(&f.rt, &format!("stats-forecast-bar-{index}"));
        assert_close(bar.radius, 8.0, &format!("forecast bar {index} radius"));
        assert!(
            bar.rect[2] <= 56.0 + STAT_TOLERANCE,
            "forecast bar {index} width {} exceeds 56",
            bar.rect[2]
        );
    }
    let divider = stats_element(&f.rt, "stats-forecast-divider");
    assert_close(divider.rect[2], 1.0, "forecast divider width");
    Ok(())
}

#[test]
fn statistics_tiles_match_the_spec_insets() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    for key in [
        "stats-tile-new",
        "stats-tile-learning",
        "stats-tile-review",
        "stats-tile-total",
    ] {
        let tile = stats_element(&f.rt, key);
        assert_close(tile.radius, 14.0, &format!("{key} radius"));
        assert_fill(tile.fill, "#181825ff", key);
        let children: Vec<rune::ElementInfo> = stats_descendants(&f.rt, &tile)
            .into_iter()
            .filter(|element| element.rect[2] > 0.0 && element.rect[3] > 0.0)
            .collect();
        assert!(!children.is_empty(), "{key} has laid-out children");
        let left = children
            .iter()
            .map(|element| element.rect[0])
            .fold(f32::INFINITY, f32::min);
        let top = children
            .iter()
            .map(|element| element.rect[1])
            .fold(f32::INFINITY, f32::min);
        assert_close(
            left - tile.rect[0],
            20.0,
            &format!("{key} horizontal inset"),
        );
        assert_close(
            top - tile.rect[1],
            16.0,
            &format!("{key} vertical inset"),
        );
    }
    Ok(())
}

#[test]
fn statistics_keys_are_unique() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let keys: Vec<String> = stats_elements(&f.rt)
        .into_iter()
        .filter_map(|element| element.key)
        .filter(|key| {
            key.starts_with("stats-") || key.starts_with("statistics-")
        })
        .collect();
    assert!(!keys.is_empty(), "statistics keys are present");
    let mut seen = HashSet::new();
    for key in keys {
        assert!(seen.insert(key.clone()), "duplicate key {key}");
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the phone heatmap test checks geometry, alignment, and scrolling"
)]
#[test]
fn statistics_phone_layout_keeps_weekdays_fixed_while_heatmap_scrolls()
-> Result<(), String> {
    let mut f = statistics_fixture_at(1, (390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    for key in [
        "stats-card-activity",
        "stats-card-forecast",
        "stats-card-cards",
    ] {
        let card = stats_element(&f.rt, key);
        assert_close(card.rect[0], 16.0, &format!("{key} x"));
        assert_close(card.rect[2], 358.0, &format!("{key} width"));
    }
    let card = stats_element(&f.rt, "stats-card-activity");
    let expected_scroller = card.rect[2] - 2.0 * 29.0 - 25.56 - 6.0;
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert_close(
        viewport.rect[2],
        expected_scroller,
        "heatmap scroller width",
    );
    assert!(viewport.scroll_axes[0], "heatmap scrolls horizontally");
    let grid = stats_element(&f.rt, "statistics-heatmap-grid");
    assert_close(grid.rect[2], 810.0, "heatmap grid width");
    assert!(
        grid.rect[2] > viewport.rect[2] + STAT_TOLERANCE,
        "heatmap grid is wider than its viewport"
    );
    assert_close(
        grid.rect[0] + grid.rect[2],
        viewport.rect[0] + viewport.rect[2],
        "heatmap grid reaches the right edge",
    );
    let today = stats_element(
        &f.rt,
        &format!("statistics-heatmap-{}", HEATMAP_DAYS - 1),
    );
    assert!(
        today.rect[0] >= viewport.rect[0] - STAT_TOLERANCE
            && today.rect[0] + today.rect[2]
                <= viewport.rect[0] + viewport.rect[2] + STAT_TOLERANCE,
        "today's cell is inside the scroller"
    );
    assert!(
        today.rect[0] > viewport.rect[0],
        "today's cell sits to the right of the scroller's left edge"
    );
    let sunday =
        f.rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("Sun"))
            .expect("weekday label")
            .rect[0];
    f.rt.update(|_, tx| {
        tx.scroll_to_instant("stats-heatmap-scroll", 300.0, 0.0);
    });
    f.rt.frame(0.8);
    let scrolled_grid = stats_element(&f.rt, "statistics-heatmap-grid");
    assert!(
        scrolled_grid.rect[0] > grid.rect[0] + STAT_TOLERANCE,
        "scrolling left moves the grid right"
    );
    f.rt.frame(0.8);
    assert_close(
        stats_element(&f.rt, "statistics-heatmap-grid").rect[0],
        scrolled_grid.rect[0],
        "a user scroll is not snapped back",
    );
    let scrolled_sunday =
        f.rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("Sun"))
            .expect("weekday label after scroll")
            .rect[0];
    assert_eq!(scrolled_sunday, sunday, "weekday labels keep a fixed x");
    for index in 0..168 {
        let cell = stats_element(&f.rt, &format!("statistics-heatmap-{index}"));
        assert_close(cell.rect[2], 28.0, &format!("cell {index} width"));
        assert_close(cell.rect[3], 28.0, &format!("cell {index} height"));
    }
    let bars = stats_element(&f.rt, "stats-forecast-bars");
    let labels: Vec<String> = stats_descendants(&f.rt, &bars)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    for day in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] {
        assert!(
            !labels.iter().any(|label| label == day),
            "compact forecast omits the {day} label"
        );
    }
    Ok(())
}

#[test]
fn statistics_desktop_heatmap_does_not_align_or_mark_aligned()
-> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 800.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    let grid = stats_element(&f.rt, "statistics-heatmap-grid");
    assert_close(
        grid.rect[0],
        viewport.rect[0],
        "desktop heatmap keeps its start",
    );
    assert_close(grid.rect[2], 810.0, "desktop heatmap grid width");
    assert!(f.rt.state.statistics.heatmap_aligned_width <= 0.0);

    Ok(())
}

#[test]
fn statistics_resizing_back_to_phone_aligns_again() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    let today = |rt: &Rt| {
        stats_element(rt, &format!("statistics-heatmap-{}", HEATMAP_DAYS - 1))
    };
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(
        today(&f.rt).rect[0] >= viewport.rect[0],
        "phone shows today"
    );

    let state = f.rt.state;
    f.rt = runtime_at_size(state, (1280.0, 800.0));
    f.rt.settle_all();
    f.rt.frame(0.0);
    let state = f.rt.state;
    f.rt = runtime_at_size(state, (390.0, 844.0));
    f.rt.settle_all();
    f.rt.frame(0.0);
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(
        today(&f.rt).rect[0] >= viewport.rect[0],
        "narrowing again brings today back"
    );
    Ok(())
}

#[test]
fn statistics_reopening_aligns_to_today_again() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    let today = |rt: &Rt| {
        stats_element(rt, &format!("statistics-heatmap-{}", HEATMAP_DAYS - 1))
    };
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(today(&f.rt).rect[0] >= viewport.rect[0], "first mount");

    f.rt.update(|state, tx| {
        dispatch(state, UiAction::OpenDecks, tx);
    });
    f.rt.frame(0.1);
    f.rt.update(|state, tx| {
        dispatch(state, UiAction::OpenStatistics, tx);
    });
    f.rt.settle_all();
    f.rt.frame(0.0);
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(
        today(&f.rt).rect[0] >= viewport.rect[0],
        "reopening statistics shows today again"
    );
    Ok(())
}

#[test]
fn statistics_phone_forecast_divider_has_even_gaps() -> Result<(), String> {
    let f = statistics_fixture_at(1, (390.0, 844.0))?;
    let divider = stats_element(&f.rt, "stats-forecast-divider");
    let before = stats_element(&f.rt, "stats-forecast-bar-6");
    let after = stats_element(&f.rt, "stats-forecast-bar-7");
    assert_close(
        divider.rect[0] - (before.rect[0] + before.rect[2]),
        12.0,
        "gap before divider",
    );
    assert_close(
        after.rect[0] - (divider.rect[0] + divider.rect[2]),
        12.0,
        "gap after divider",
    );
    Ok(())
}

#[test]
fn statistics_mid_width_uses_desktop_padding_and_forecast_spacing()
-> Result<(), String> {
    let f = statistics_fixture_at(1, (1200.0, 800.0))?;
    for key in [
        "stats-card-activity",
        "stats-card-forecast",
        "stats-card-cards",
    ] {
        let card = stats_element(&f.rt, key);
        assert_close(card.rect[0], 264.0, &format!("{key} x"));
        assert_close(card.rect[2], 904.0, &format!("{key} width"));
    }
    let bars = stats_element(&f.rt, "stats-forecast-bars");
    for index in [0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12] {
        let current =
            stats_element(&f.rt, &format!("stats-forecast-bar-{index}"));
        let next =
            stats_element(&f.rt, &format!("stats-forecast-bar-{}", index + 1));
        assert_close(
            next.rect[0] - (current.rect[0] + current.rect[2]),
            10.0,
            &format!("forecast gap {index}"),
        );
    }
    let sizes: Vec<f32> = stats_descendants(&f.rt, &bars)
        .into_iter()
        .filter_map(|element| element.text_style.map(|style| style.size))
        .collect();
    assert!(
        sizes.len() >= 28,
        "forecast bars label their values and days"
    );
    assert!(
        sizes
            .iter()
            .all(|size| (size - 13.0).abs() <= STAT_TOLERANCE),
        "forecast text uses the desktop size, got {sizes:?}"
    );
    Ok(())
}

#[test]
fn statistics_large_totals_are_grouped_in_subtitles() -> Result<(), String> {
    let mut f = statistics_fixture(1)?;
    for _ in 0..40 {
        if !f.rt.state.statistics.pending {
            break;
        }
        f.rt.frame(0.05);
    }
    assert!(!f.rt.state.statistics.pending, "statistics read settles");
    f.rt.update(|state, _| {
        let statistics = &mut state.statistics;
        statistics.generation = statistics.generation.wrapping_add(1);
        statistics.stats.total_reviews = 41_148;
        statistics.stats.days[0].reviews = 41_148;
    });
    f.rt.frame(0.0);

    let forecast = stats_element(&f.rt, "stats-card-forecast");
    let forecast_texts: Vec<String> = stats_descendants(&f.rt, &forecast)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        forecast_texts
            .iter()
            .any(|text| text == "41,148 reviews, 0s studied"),
        "forecast subtitle groups thousands, got {forecast_texts:?}"
    );

    let activity = stats_element(&f.rt, "stats-card-activity");
    let activity_texts: Vec<String> = stats_descendants(&f.rt, &activity)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        activity_texts
            .iter()
            .any(|text| text == "168 days, 41,148 reviews, max 41,148/day"),
        "activity subtitle groups thousands, got {activity_texts:?}"
    );

    Ok(())
}

#[test]
fn reduced_motion_toast_needs_no_continuous_frames() -> Result<(), String> {
    let (_dir, mut reduced) = toast_runtime(true)?;
    let mut animating_frames = 0;
    for _ in 0..60 {
        animating_frames += usize::from(reduced.frame(1.0 / 60.0));
        assert!(
            reduced
                .elements()
                .iter()
                .any(|element| element.key.as_deref() == Some("toast-card-1")
                    && !element.exiting),
            "the toast stays visible while frames are counted"
        );
    }
    assert_eq!(
        animating_frames, 0,
        "a static countdown must not request animating frames"
    );

    let (_dir, mut normal) = toast_runtime(false)?;
    let animating_frames: usize =
        (0..10).map(|_| usize::from(normal.frame(1.0 / 60.0))).sum();
    assert_eq!(
        animating_frames, 10,
        "normal motion still animates the countdown"
    );
    Ok(())
}

fn color_near(actual: rune::Color, expected: rune::Color) -> bool {
    (actual.r - expected.r).abs() < 0.01
        && (actual.g - expected.g).abs() < 0.01
        && (actual.b - expected.b).abs() < 0.01
        && (actual.a - expected.a).abs() < 0.01
}

fn element_by_key(rt: &Rt, key: &str) -> Result<rune::ElementInfo, String> {
    rt.elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .ok_or_else(|| format!("no element with key {key}"))
}

#[derive(Debug, PartialEq)]
struct ModeStyle {
    selected: bool,
    fill: String,
    border: String,
    heading: String,
}

fn mode_style(rt: &Rt, title: &str) -> Result<ModeStyle, String> {
    let elements = rt.elements();
    let index = elements
        .iter()
        .position(|element| {
            element.text.as_deref() == Some(title)
                || element.label.as_deref() == Some(title)
        })
        .ok_or_else(|| format!("no mode button titled {title}"))?;
    let heading = elements
        .get(index)
        .ok_or_else(|| format!("no mode button titled {title}"))?;
    let mut button = heading;
    let mut parent = heading.parent;
    while let Some(index) = parent {
        let Some(candidate) = elements.get(index) else {
            break;
        };
        if candidate.role == "button"
            || candidate.role == "radio"
            || (candidate.fill.a > 0.0 && candidate.rect[3] <= 100.0)
        {
            button = candidate;
            break;
        }
        parent = candidate.parent;
    }
    Ok(ModeStyle {
        selected: button.item_selected,
        fill: button.fill.hex(),
        border: button
            .border_color
            .map_or_else(String::new, rune::Color::hex),
        heading: heading
            .text_color
            .map_or_else(String::new, rune::Color::hex),
    })
}

#[test]
fn add_card_shows_five_supported_note_type_cards_in_reference_order()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let radios: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let labels = [
        "Basic",
        "Basic + reversed",
        "Optional reversed",
        "Cloze",
        "Image occlusion",
    ];
    assert_eq!(radios.len(), labels.len(), "one card per note type");
    for (card, label) in radios.iter().zip(labels) {
        assert_eq!(card.label.as_deref(), Some(label), "note type card order");
        assert!(
            card.key
                .as_deref()
                .is_some_and(|key| key.starts_with("add-model-tab-")),
            "note type {label} keeps its tab key"
        );
        let first_height =
            radios.first().map(|card| card.rect[3]).unwrap_or_default();
        assert!(
            near(card.rect[3], first_height),
            "{label} card height matches the other cards: {} vs {first_height}",
            card.rect[3]
        );
        assert!(
            card.rect[3] + 1.0 >= 88.0,
            "{label} card is at least 88 points tall: {}",
            card.rect[3]
        );
        assert!(near(card.radius, 16.0), "{label} card radius");
    }
    Ok(())
}

#[test]
fn add_card_geometry_and_styles_match_the_measurements() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);

    let page = element_by_key(&f.rt, "add-page")?;
    assert!(near(page.rect[0], 264.0), "page x: {}", page.rect[0]);
    assert!(near(page.rect[2], 984.0), "page width: {}", page.rect[2]);

    let header = element_by_key(&f.rt, "add-header")?;
    assert!(near(header.rect[1], 40.0), "header y: {}", header.rect[1]);
    assert!(
        near(header.rect[3], 56.0),
        "header height: {}",
        header.rect[3]
    );

    let title =
        f.rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("New card"))
            .ok_or("no New card title")?;
    let style = title.text_style.ok_or("no title text style")?;
    assert!(near(style.size, 28.0), "title size: {}", style.size);
    assert!(near(style.weight, 700.0), "title weight: {}", style.weight);
    assert!(
        (style.tracking + 0.28).abs() < 0.02,
        "title tracking: {}",
        style.tracking
    );

    let preview = element_by_key(&f.rt, "add-preview")?;
    assert!(
        near(preview.rect[2], 400.0),
        "preview width: {}",
        preview.rect[2]
    );
    assert!(near(preview.radius, 20.0), "preview radius");
    assert!(
        color_near(preview.fill, theme::mocha().surface0),
        "preview fill: {}",
        preview.fill.hex()
    );

    let save = element_by_key(&f.rt, "add-save")?;
    assert!(near(save.rect[3], 52.0), "save height: {}", save.rect[3]);
    assert!(near(save.radius, 14.0), "save radius");
    assert!(
        color_near(save.fill, theme::mocha().mauve),
        "save fill: {}",
        save.fill.hex()
    );
    Ok(())
}

#[test]
fn ctrl_shift_c_inserts_a_cloze_marker_into_the_focused_field()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_label(&mut f.rt, "Cloze")?;
    f.rt.frame(STEP);
    click_label(&mut f.rt, "Text")?;
    text(&mut f.rt, "answer me");
    assert_eq!(field_text(&f.rt, "Text").as_deref(), Some("answer me"));

    press(
        &mut f.rt,
        Key::Command('c'),
        Mods {
            cmd: true,
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
    let value = field_text(&f.rt, "Text").ok_or("no Text field")?;
    assert!(
        value.contains("{{c1::"),
        "the shortcut inserts a cloze marker: {value}"
    );
    Ok(())
}

#[test]
fn occlusion_modes_show_the_mockup_captions_and_switch() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);

    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    for caption in [
        "Hide all, guess one",
        "Every mask shows; one is revealed per card",
        "Hide one, guess one",
        "Only the mask being tested is shown",
    ] {
        assert!(
            texts.iter().any(|text| text == caption),
            "missing mode caption {caption}"
        );
    }

    let before = mode_style(&f.rt, "Hide one, guess one")?;
    let target =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.text.as_deref()
                    == Some("Only the mask being tested is shown")
                    || element.text.as_deref() == Some("Hide one, guess one")
            })
            .map(|element| element.rect)
            .ok_or("no second mode button")?;
    click_center(&mut f.rt, target);
    f.rt.frame(STEP);
    let after = mode_style(&f.rt, "Hide one, guess one")?;
    assert_ne!(before, after, "the second mode becomes the selected one");
    Ok(())
}

#[test]
fn duplicate_stock_kind_models_stay_selectable() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        let mut model = StockModelKind::Basic.definition();
        model.id = 999;
        model.name = "Biology".to_owned();
        state.models.push(model);
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);
    assert!(
        f.rt.elements().iter().any(|element| element.role == "radio"
            && element.label.as_deref() == Some("Biology")),
        "a renamed model with a duplicate stock kind keeps its tab"
    );
    Ok(())
}

#[test]
fn genanki_note_types_do_not_add_extra_tabs() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        let mut model = StockModelKind::BasicAndReversed.definition();
        model.id = 999;
        model.name = "Basic (and reversed card) (genanki)".to_owned();
        model.original_stock_kind = None;
        state.models.push(model);
        let mut stale = StockModelKind::BasicAndReversed.definition();
        stale.id = 1000;
        stale.original_stock_kind = Some(1);
        state.models.push(stale);
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);

    let radios: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .collect();
    let labels = [
        "Basic",
        "Basic + reversed",
        "Optional reversed",
        "Cloze",
        "Image occlusion",
    ];
    assert_eq!(radios.len(), labels.len(), "no raw genanki tab");
    for (card, label) in radios.iter().zip(labels) {
        assert_eq!(card.label.as_deref(), Some(label));
    }
    assert!(
        radios
            .iter()
            .all(|card| !card.label.as_deref().is_some_and(|label| label
                .to_ascii_lowercase()
                .contains("genanki"))),
        "note type labels stay generic"
    );
    let reversed = radios
        .iter()
        .find(|card| card.label.as_deref() == Some("Basic + reversed"))
        .ok_or("no reversed card tab")?;
    click_center(&mut f.rt, reversed.rect);
    f.rt.frame(STEP);
    let selected = f.rt.state.add.model_index;
    assert_eq!(
        f.rt.state.models[selected].id, 999,
        "the installed genanki model is selected"
    );
    Ok(())
}

#[test]
fn imported_basic_duplicate_does_not_add_a_card_type() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| {
        let mut duplicate = StockModelKind::Basic.definition();
        duplicate.id = 999;
        duplicate.name = "Basic_".to_owned();
        duplicate.original_stock_kind = None;
        state.models.push(duplicate);
        dispatch(state, UiAction::OpenAdd, tx);
    });
    f.rt.frame(STEP);

    let labels: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| !element.exiting && element.role == "radio")
            .filter_map(|element| element.label)
            .collect();
    assert_eq!(
        labels,
        [
            "Basic",
            "Basic + reversed",
            "Optional reversed",
            "Cloze",
            "Image occlusion",
        ],
        "the imported duplicate stays out of the card types"
    );
    assert!(
        f.rt.state.models.iter().any(|model| model.name == "Basic_"),
        "the model stays in the collection"
    );
    Ok(())
}

#[test]
fn add_card_scroll_view_has_a_scroll_bar_and_bottom_padding()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.set_viewport((1280.0, 500.0), 1.0);
    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("add-scroll"));
    f.rt.frame(STEP);

    assert!(
        f.rt.elements().iter().any(|element| {
            element.key.as_deref() == Some("scroll-bar")
                && element.path.contains("add-scroll")
        }),
        "the add form uses the shared scroll bar"
    );

    let save = element_by_key(&f.rt, "add-save")?;
    let bottom = save.rect[1] + save.rect[3];
    assert!(
        near(bottom, 436.0),
        "the save button keeps 64 points of bottom padding: {bottom}"
    );
    Ok(())
}

#[test]
fn decks_table_mounts_only_a_window_of_rows() -> Result<(), String> {
    let mut f = large_decks_fixture()?;
    let mounted = row_count(&f.rt, "deck-row-");
    assert!(mounted > 0 && mounted < 120, "mounted deck rows: {mounted}");
    assert!(f.rt.find("deck-row-000 Parent").is_some());
    assert!(f.rt.find("deck-row-Zzz Parent").is_none());

    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("decks-scroll"));
    f.rt.frame(STEP);
    assert!(f.rt.find("deck-row-Zzz Parent").is_some());
    let mounted = row_count(&f.rt, "deck-row-");
    assert!(mounted < 120, "mounted deck rows at the end: {mounted}");
    Ok(())
}

#[test]
fn virtual_decks_search_keeps_deep_ancestors() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.state
        .store
        .create_deck("Parent::Child::Grand")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);
    click_key(&mut f.rt, "decks-search")?;
    text(&mut f.rt, "Grand");

    assert_eq!(row_count(&f.rt, "deck-row-"), 3);
    assert!(f.rt.find("deck-row-Parent").is_some());
    assert!(f.rt.find("deck-row-Parent::Child").is_some());
    assert!(f.rt.find("deck-row-Parent::Child::Grand").is_some());
    Ok(())
}

#[test]
fn virtual_decks_search_and_expansion_still_find_rows() -> Result<(), String> {
    let mut f = large_decks_fixture()?;
    click_key(&mut f.rt, "decks-search")?;
    text(&mut f.rt, "CHILD 09");
    assert_eq!(
        row_count(&f.rt, "deck-row-"),
        2,
        "search keeps its ancestor"
    );
    assert!(f.rt.find("deck-row-000 Parent").is_some());
    assert!(f.rt.find("deck-row-000 Parent::Child 09").is_some());

    f.rt.update(|state, _| {
        state.decks_ui.search.clear();
        state.decks_ui.invalidate();
    });
    f.rt.frame(STEP);
    assert!(f.rt.find("deck-row-000 Parent::Child 09").is_none());

    click_key(&mut f.rt, "decks-chevron-000 Parent")?;
    f.rt.frame(STEP);
    assert!(f.rt.find("deck-row-000 Parent::Child 09").is_some());
    Ok(())
}

#[test]
fn wheel_outside_screen_content_scrolls_the_page() -> Result<(), String> {
    let mut f = seed(100, no_save())?;
    for index in 0..100 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("Deck {index:04}"))
                .map_err(|error| error.to_string())?;
    }
    let state = f.rt.state;
    f.rt = runtime_at_size(state, (1600.0, 600.0));
    f.rt.state.options.paths.collection = f.dir.path().join("collection.anki2");
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });

    for (view, marker) in [
        (View::Decks, "decks-table"),
        (View::Browse, "browse-rows"),
        (View::AddCard, "add-header"),
        (View::Settings, "settings-study"),
        (View::Statistics, "stats-card-activity"),
    ] {
        f.rt.update(|state, tx| state.goto(view, tx));
        f.rt.frame(0.8);
        if view == View::Browse {
            expand_browse_decks(&mut f.rt)?;
        }
        let before = by_key(&f.rt, marker).rect[1];
        f.rt.wheel(1590.0, 300.0, -120.0);
        f.rt.frame(STEP);
        let after = by_key(&f.rt, marker).rect[1];
        assert!(
            after < before - 50.0,
            "{view:?} did not scroll from outside its content: {before} -> {after}"
        );
    }

    Ok(())
}

fn answer_fixture_at(
    count: usize,
    viewport: (f32, f32),
) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at_size(state, viewport);
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    Ok(f)
}

#[test]
fn compact_rating_cells_center_names_without_keycaps() -> Result<(), String> {
    let f = answer_fixture_at(1, (320.0, 568.0))?;
    let ratings = [
        (Rating::Again, "Again"),
        (Rating::Hard, "Hard"),
        (Rating::Good, "Good"),
        (Rating::Easy, "Easy"),
    ];
    for (rating, name) in ratings {
        let cell =
            stats_element(&f.rt, &format!("review-rating-{}", rating.code()));
        let descendants = stats_descendants(&f.rt, &cell);
        let labels: Vec<ElementInfo> = descendants
            .iter()
            .filter(|element| element.text.as_deref() == Some(name))
            .cloned()
            .collect();
        assert_eq!(labels.len(), 1, "{name} has one name label");
        let label = &labels[0];
        let label_center = label.rect[0] + label.rect[2] / 2.0;
        let cell_center = cell.rect[0] + cell.rect[2] / 2.0;
        assert_close(label_center, cell_center, &format!("{name} name center"));

        let key =
            display_answer_key(f.rt.state.options.study.answer_key(rating));
        assert!(
            !descendants
                .iter()
                .any(|element| element.text.as_deref() == Some(key.as_str())),
            "compact {name} has no {key} keycap"
        );
    }
    Ok(())
}

#[test]
fn long_review_card_keeps_bottom_padding_when_scrolled() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("seeded card is missing")?;
    let mut note =
        f.rt.state
            .store
            .note(card.note_id)
            .map_err(|error| error.to_string())?
            .ok_or("seeded note is missing")?;
    let line = "Beispiel: Wir wissen, dass die practicing developers ihre Karten \
        wiederholen müssen, und wir fordern, dass die Übungen lang genug sind, \
        damit der Text im Fenster umbricht.";
    note.fields[0] = format!("{line}\n").repeat(80);
    f.rt.state
        .store
        .update_note(&note, f.deck)
        .map_err(|error| error.to_string())?;
    start_review(&mut f);

    let viewport = by_key(&f.rt, "review-stage-scroll");
    assert!(
        by_key(&f.rt, "review-stage-content").rect[3] > viewport.rect[3],
        "the long card overflows the stage"
    );
    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("review-stage-scroll"));
    f.rt.frame(STEP);
    assert!(
        by_key(&f.rt, "review-stage-content").rect[1] < viewport.rect[1],
        "the stage scrolled to the end"
    );

    let scroll = by_key(&f.rt, "review-stage-scroll-area");
    let last =
        f.rt.elements()
            .into_iter()
            .filter(|element| element.text.as_deref() == Some(line))
            .map(|element| element.rect[1] + element.rect[3])
            .fold(f32::NEG_INFINITY, f32::max);
    assert!(last.is_finite(), "the long card text mounted");
    let viewport_bottom = scroll.rect[1] + scroll.rect[3];
    assert!(
        viewport_bottom - last >= theme::SPACE_BLOCK,
        "the last line has bottom padding inside the viewport"
    );
    let panel =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref().is_some_and(|key| {
                    key.starts_with("review-stage-") && !key.contains("scroll")
                })
            })
            .ok_or("the review stage has no panel")?;
    assert!(
        panel.rect[1] + panel.rect[3] - last
            >= theme::SPACE_GUTTER + theme::SPACE_BLOCK,
        "the last line keeps clear of the panel border"
    );

    let thumb =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref() == Some("thumb")
                    && element.path.contains("review-stage-scroll-area")
            })
            .ok_or("the review stage has no scroll bar thumb")?;
    assert!(thumb.rect[3] > 0.0, "the scroll bar thumb is visible");
    assert!(
        !color_near(thumb.fill, f.rt.state.colors().surface0),
        "the scroll bar thumb contrasts with the panel"
    );
    Ok(())
}

fn math_fixture(count: usize, syntax: MathSyntax) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    f.rt.update(|state, _| state.options.math_syntax = syntax);
    Ok(f)
}

fn saved_note(f: &Fixture, index: usize) -> Result<Note, String> {
    let cards =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?;
    let card_id = *cards.get(index).ok_or("missing saved card")?;
    let card =
        f.rt.state
            .store
            .card(card_id)
            .map_err(|error| error.to_string())?
            .ok_or("missing card")?;
    f.rt.state
        .store
        .note(card.note_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "missing note".to_owned())
}

fn math_button_rect(rt: &Rt) -> Result<[f32; 4], String> {
    rt.elements()
        .into_iter()
        .find(|element| element.help.as_deref() == Some("Inline math"))
        .map(|element| element.rect)
        .ok_or_else(|| "no math toolbar button".to_owned())
}

#[test]
fn picking_a_math_syntax_segment_saves_the_setting() -> Result<(), String> {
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
    assert_eq!(f.rt.state.options.math_syntax, MathSyntax::Latex);

    click_label(&mut f.rt, "Typst")?;
    assert_eq!(f.rt.state.options.math_syntax, MathSyntax::Typst);
    let values = saved_settings.lock().map_err(|error| error.to_string())?;
    assert_eq!(
        values.last().map(|settings| settings.math_syntax),
        Some(MathSyntax::Typst)
    );
    Ok(())
}

#[test]
fn typst_math_is_stored_as_latex_when_saving_a_note() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    let note = saved_note(&f, 0)?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("\\(x^2\\)"),
        "Typst input is written as an Anki math span"
    );
    Ok(())
}

#[test]
fn unclosed_typst_math_blocks_the_save() -> Result<(), String> {
    let mut f = math_fixture(1, MathSyntax::Typst)?;
    let before =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .len();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    let after =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .len();
    assert_eq!(after, before, "an invalid field writes nothing");
    let error =
        f.rt.state
            .add
            .errors
            .get("math:0")
            .ok_or("no error for the invalid field")?;
    assert!(error.contains("math"), "unexpected error: {error}");
    Ok(())
}

#[test]
fn editing_a_typst_note_shows_and_keeps_typst_math() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let card_id =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .first()
            .copied()
            .ok_or("no saved card")?;
    let note_id = saved_note(&f, 0)?.id;

    f.rt.update(|state, tx| {
        add_card::edit_note(state, card_id, note_id, tx);
    });
    f.rt.frame(STEP);
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("$x^2$"),
        "the editor shows the reverse-converted field"
    );

    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let note = saved_note(&f, 0)?;
    assert_eq!(note.id, note_id);
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("\\(x^2\\)"),
        "an untouched edit keeps the stored LaTeX"
    );
    Ok(())
}

#[test]
fn the_math_toolbar_follows_the_syntax_setting() -> Result<(), String> {
    for (syntax, delimiters) in
        [(MathSyntax::Typst, "$$"), (MathSyntax::Latex, "\\(\\)")]
    {
        let mut f = math_fixture(0, syntax)?;
        f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
        f.rt.frame(STEP);
        click_key(&mut f.rt, "add-field-0")?;
        let rect = math_button_rect(&f.rt)?;
        click_center(&mut f.rt, rect);
        assert_eq!(
            field_text(&f.rt, "Front").as_deref(),
            Some(delimiters),
            "the math button inserts the delimiters for {syntax:?}"
        );
    }
    Ok(())
}

#[test]
fn desktop_rating_cells_keep_their_keycaps() -> Result<(), String> {
    let f = answer_fixture_at(1, (1280.0, 800.0))?;
    for rating in [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy] {
        let cell =
            stats_element(&f.rt, &format!("review-rating-{}", rating.code()));
        let key =
            display_answer_key(f.rt.state.options.study.answer_key(rating));
        assert!(
            stats_descendants(&f.rt, &cell)
                .iter()
                .any(|element| element.text.as_deref() == Some(key.as_str())),
            "desktop {rating:?} keeps its {key} keycap"
        );
    }
    Ok(())
}

#[test]
fn latex_mode_keeps_dollar_delimiters_byte_for_byte() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Latex)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));

    let note = saved_note(&f, 0)?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("$x^2$"),
        "LaTeX mode leaves the editor text untouched"
    );
    Ok(())
}

/// Types `$x^2$` into the front field and saves in Typst mode.
fn save_typst_note(f: &mut Fixture) -> Result<(Id, Id), String> {
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2$");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let card_id =
        f.rt.state
            .store
            .find_cards("")
            .map_err(|error| error.to_string())?
            .first()
            .copied()
            .ok_or("no saved card")?;
    Ok((card_id, saved_note(f, 0)?.id))
}

#[test]
fn switching_syntax_mid_edit_keeps_the_stored_latex() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    let (card_id, note_id) = save_typst_note(&mut f)?;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);

    f.rt.update(|state, _| state.options.math_syntax = MathSyntax::Latex);
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    let note = saved_note(&f, 0)?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("\\(x^2\\)"),
        "an untouched draft keeps its stored LaTeX after a settings change"
    );

    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("\\(x^2\\)"),
        "a draft opened after the change follows the new setting"
    );
    Ok(())
}

#[test]
fn an_open_typst_draft_keeps_its_delimiters_after_the_setting_changes()
-> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    let (card_id, note_id) = save_typst_note(&mut f)?;
    f.rt.update(|state, tx| add_card::edit_note(state, card_id, note_id, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| state.options.math_syntax = MathSyntax::Latex);

    let rect = math_button_rect(&f.rt)?;
    click_center(&mut f.rt, rect);
    assert_eq!(
        field_text(&f.rt, "Front").as_deref(),
        Some("$x^2$$$"),
        "the toolbar follows the open draft, not the changed setting"
    );
    Ok(())
}

#[test]
fn a_mode_change_clears_a_stale_math_error() -> Result<(), String> {
    let mut f = math_fixture(0, MathSyntax::Typst)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "$x^2");
    assert!(
        f.rt.state.add.errors.contains_key("math:0"),
        "an unclosed span reports a field error"
    );

    f.rt.update(|state, _| state.options.math_syntax = MathSyntax::Latex);
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert!(
        !f.rt.state.add.errors.contains_key("math:0"),
        "the field is valid again and must not keep the old error"
    );
    Ok(())
}

#[test]
fn selected_occlusion_mask_keeps_the_remove_button_and_outline()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| add_card::seed_occlusion_scene(state));
    f.rt.frame(STEP);

    assert_fill(
        by_key(&f.rt, "io-mask-1").fill,
        "#cba6f7e0",
        "selected mask fill",
    );
    assert_border(
        by_key(&f.rt, "io-mask-1").border_color,
        "#fab387ff",
        "selected mask border",
    );
    assert_border(
        by_key(&f.rt, "io-mask-0").border_color,
        "#cba6f7ff",
        "unselected mask border",
    );

    let elements = f.rt.elements();
    assert_eq!(
        elements
            .iter()
            .filter(|element| element.label.as_deref() == Some("Remove mask"))
            .count(),
        1,
        "the remove button stays on the selected mask"
    );
    let dots = elements.iter().filter(|element| {
        element.fill.hex() == "#fab387ff"
            && near(element.radius, 5.0)
            && near(element.rect[2], 10.0)
            && near(element.rect[3], 10.0)
    });
    assert_eq!(dots.count(), 0, "corner resize dots are gone");
    Ok(())
}
