//! Card sounds: a card appears and reveals in silence, and a click on a
//! sound's row plays that file until the next click stops it.

use super::{
    Fixture, click_key, expand_browse_decks, no_save, press, runtime,
    start_review, text,
};
use crate::{
    Options,
    app::{Launch, State, UiAction, View, dispatch},
    sound,
};
use ranki_model::{NewNote, StockModelKind, Store};
use rune::{Key, Mods};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The files a frame asked the sink to play, in the order it asked.
type Played = Arc<Mutex<Vec<String>>>;

/// A sink that records what a frame asked for, standing in for the device.
#[derive(Default)]
struct Recorder {
    played: Played,
    /// The file the device would be playing now.
    playing: Mutex<Option<PathBuf>>,
}

impl sound::Sink for Recorder {
    fn play(&self, path: PathBuf) {
        if let Ok(mut played) = self.played.lock() {
            played.push(file_name(&path));
        }
        *self.playing.lock().expect("playing") = Some(path);
    }

    fn stop(&self) {
        *self.playing.lock().expect("playing") = None;
    }

    fn playing(&self) -> Option<PathBuf> {
        self.playing.lock().expect("playing").clone()
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A one-card collection whose two sides name a sound each.
fn sound_fixture() -> Result<(Fixture, Arc<Recorder>), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = dir.path().join("collection.anki2");
    let mut store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let model = store
        .ensure_model(StockModelKind::Basic)
        .map_err(|error| error.to_string())?;
    let deck = store
        .create_deck("Sounds")
        .map_err(|error| error.to_string())?;
    let note = NewNote {
        model_id: model.id,
        deck_id: deck.id,
        fields: vec![
            String::from("[sound:question.mp3]"),
            String::from("[sound:answer.mp3]"),
        ],
        tags: Vec::new(),
    };
    let cards = store.add_note(&note).map_err(|error| error.to_string())?;
    let media_dir = dir.path().join("collection.media");
    fs::create_dir_all(&media_dir).map_err(|error| error.to_string())?;
    fs::write(media_dir.join("question.mp3"), b"question")
        .map_err(|error| error.to_string())?;
    fs::write(media_dir.join("answer.mp3"), b"answer")
        .map_err(|error| error.to_string())?;

    let mut options = Options::default();
    options.paths.collection = path;
    options.paths.media_dir = media_dir;
    let mut state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    let recorder = Arc::new(Recorder::default());
    let sink: Arc<dyn sound::Sink> =
        Arc::clone(&recorder) as Arc<dyn sound::Sink>;
    state.sound = sound::Player::with_sink(sink);
    Ok((
        Fixture {
            dir,
            rt: runtime(state),
            deck: deck.id,
            cards,
        },
        recorder,
    ))
}

fn heard(recorder: &Recorder) -> Vec<String> {
    recorder
        .played
        .lock()
        .map(|names| names.clone())
        .unwrap_or_default()
}

fn playing(recorder: &Recorder) -> Option<String> {
    recorder
        .playing
        .lock()
        .expect("playing")
        .as_deref()
        .map(file_name)
}

#[test]
fn a_card_shows_and_reveals_without_playing_its_sounds() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    start_review(&mut f);
    assert!(heard(&recorder).is_empty(), "the card appears silently");

    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    assert!(heard(&recorder).is_empty(), "the answer shows silently");

    press(&mut f.rt, Key::Text(String::from("r")), Mods::default());
    press(&mut f.rt, Key::Text(String::from("r")), Mods::default());
    for _ in 0..40 {
        f.rt.frame(0.25);
    }
    assert!(
        heard(&recorder).is_empty(),
        "hiding and revealing the answer again plays nothing"
    );
    Ok(())
}

#[test]
fn clicking_a_sound_row_plays_it_once() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    start_review(&mut f);
    assert!(heard(&recorder).is_empty(), "the card appears silently");

    click_key(&mut f.rt, "sound-question.mp3")?;
    for _ in 0..40 {
        f.rt.frame(0.25);
    }
    assert_eq!(
        heard(&recorder),
        ["question.mp3"],
        "one click plays the file once, and nothing repeats it"
    );

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(
        heard(&recorder),
        ["question.mp3"],
        "a second click stops the sound instead of playing it again"
    );
    assert_eq!(playing(&recorder), None, "the row is quiet again");
    Ok(())
}

#[test]
fn a_burst_of_clicks_plays_one_sound() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    start_review(&mut f);

    for _ in 0..5 {
        click_key(&mut f.rt, "sound-question.mp3")?;
    }
    assert_eq!(
        heard(&recorder),
        ["question.mp3", "question.mp3", "question.mp3"],
        "clicks alternate between playing and stopping, never line sounds up"
    );
    Ok(())
}

#[test]
fn leaving_the_card_stops_its_sound() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    start_review(&mut f);

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(playing(&recorder).as_deref(), Some("question.mp3"));

    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    press(&mut f.rt, Key::Text(String::from("1")), Mods::default());
    for _ in 0..40 {
        f.rt.frame(0.25);
    }
    assert_eq!(
        playing(&recorder),
        None,
        "the graded card takes its sound with it"
    );
    Ok(())
}

#[test]
fn editing_the_card_stops_its_sound() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    start_review(&mut f);

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(playing(&recorder).as_deref(), Some("question.mp3"));

    f.rt.update(|state, tx| dispatch(state, UiAction::EditCard, tx));
    f.rt.frame(super::STEP);
    assert_eq!(
        playing(&recorder),
        None,
        "the edit form does not inherit the card's sound"
    );
    Ok(())
}

#[test]
fn going_back_to_the_decks_stops_the_sound() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    start_review(&mut f);

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(playing(&recorder).as_deref(), Some("question.mp3"));

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenDecks, tx));
    f.rt.frame(super::STEP);
    assert_eq!(playing(&recorder), None, "the decks screen is silent");
    Ok(())
}

#[test]
fn a_sound_row_plays_from_the_add_preview() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(super::STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "[sound:question.mp3]");
    let before = heard(&recorder).len();

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(
        heard(&recorder).len(),
        before.saturating_add(1),
        "the preview row plays the sound the draft names"
    );
    Ok(())
}

#[test]
fn a_sound_row_plays_from_the_browse_detail() -> Result<(), String> {
    let (mut f, recorder) = sound_fixture()?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(super::STEP);
    expand_browse_decks(&mut f.rt)?;
    let before = heard(&recorder).len();

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(
        heard(&recorder).len(),
        before.saturating_add(1),
        "the detail row plays the sound the field names"
    );
    Ok(())
}
