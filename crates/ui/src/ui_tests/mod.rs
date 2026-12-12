//! Behavior tests for the headless Rune UI. Real SQLite collections keep the
//! store assertions honest; `rune::Runtime` supplies frames, pointers and keys.

mod add_card;
mod browse;
mod decks;
mod exam;
mod filtered_deck;
mod math_parity;
mod motion_off;
mod note_types;
mod overflow;
mod review;
mod settings;
mod shortcuts;
mod sync;
mod tags;

use crate::{
    Options, SettingsSaver,
    app::{Launch, State, on_key, poll, view},
    browse::Queue,
    review::start,
};
use ranki_model::{
    BrowseCard, Card, CardWithNote, Deck, DeckStats, DeckSteps, DeckTotals,
    DueForecast, Id, NewNote, Note, NoteModel, ReviewDecision, StockModelKind,
    Store, StoreError, Timing,
};
use rune::{ElementInfo, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

type Rt = Runtime<State>;

/// Enough time between key presses to clear the review grade debounce.
const STEP: f64 = 0.2;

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
    browse: Arc<AtomicUsize>,
    fail_rows: Arc<AtomicBool>,
}

impl DeckCalls {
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

    fn model_note_counts(&self) -> Result<HashMap<Id, usize>, StoreError> {
        self.inner.model_note_counts()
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

    fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        self.inner.load_balancer_enabled()
    }

    fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        self.inner.fsrs_enabled()
    }

    fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
        self.inner.collection_warnings()
    }

    fn reschedule_deck(
        &mut self,
        deck_id: Id,
        settings: &ranki_model::Settings,
    ) -> Result<usize, StoreError> {
        self.inner.reschedule_deck(deck_id, settings)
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

    fn update_note_type(&mut self, note: &Note) -> Result<Vec<Id>, StoreError> {
        self.inner.update_note_type(note)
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
    ) -> Result<DueForecast, StoreError> {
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
        shared_update: None,
    });
    let rt = runtime(state);
    Ok(Fixture {
        dir,
        rt,
        deck,
        cards,
    })
}

/// A collection holding one type-in-the-answer card.
fn typing_seed() -> Result<Fixture, String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = dir.path().join("collection.anki2");
    let mut store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let model = store
        .ensure_model(StockModelKind::BasicTyping)
        .map_err(|error| error.to_string())?;
    let deck = store
        .create_deck("Seeded")
        .map_err(|error| error.to_string())?;
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec!["Capital of France?".to_owned(), "Paris".to_owned()],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    let mut options = Options::default();
    options.paths.collection = path;
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    let rt = runtime(state);
    Ok(Fixture {
        dir,
        rt,
        deck: deck.id,
        cards,
    })
}

/// A collection holding one Basic card, its question and answer as given.
fn question_seed(question: &str, answer: &str) -> Result<Fixture, String> {
    fields_seed(&[(question, answer)])
}

/// A collection holding one Basic card per front and back pair, in order.
fn fields_seed(notes: &[(&str, &str)]) -> Result<Fixture, String> {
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
    for (front, back) in notes {
        cards.extend(
            store
                .add_note(&NewNote {
                    model_id: model.id,
                    deck_id: deck.id,
                    fields: vec![(*front).to_owned(), (*back).to_owned()],
                    tags: Vec::new(),
                })
                .map_err(|error| error.to_string())?,
        );
    }
    let mut options = Options::default();
    options.paths.collection = path;
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    let rt = runtime(state);
    Ok(Fixture {
        dir,
        rt,
        deck: deck.id,
        cards,
    })
}

fn runtime(state: State) -> Rt {
    runtime_at(state, (1280.0, 800.0))
}

fn runtime_at(state: State, viewport: (f32, f32)) -> Rt {
    runtime_in(state, viewport, true)
}

fn runtime_in(mut state: State, viewport: (f32, f32), dark: bool) -> Rt {
    // A test asserts on the collection right after an action, so the write
    // lands before the action returns.
    state.browse.queue = Queue::inline();
    let mut rt = Runtime::new(state, view, viewport, Env::new(dark, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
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

/// Clicks with modifiers held, as a Shift or Ctrl click arrives.
fn click_key_with(rt: &mut Rt, key: &str, mods: Mods) -> Result<(), String> {
    let (x, y) = rt
        .find(key)
        .ok_or_else(|| format!("no element with key {key}"))?;
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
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
        if rt.state.browse.expanded.contains(&path) {
            continue;
        }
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

fn by_key(rt: &Rt, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element with key {key}"))
}

/// Whether `element` sits where its layout puts it, within half a point.
fn placed(element: &ElementInfo) -> bool {
    element
        .rect
        .iter()
        .zip(element.target.iter())
        .all(|(now, want)| (now - want).abs() <= 0.5)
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

fn start_review(f: &mut Fixture) {
    let deck = f.deck;
    f.rt.update(|state, tx| start(state, Some(deck), tx));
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
        shared_update: None,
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
