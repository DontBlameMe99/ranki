//! Card sounds: a card appears and reveals in silence, and a click on a
//! sound's row plays that file.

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
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The files a frame asked the sink to play, in the order it asked.
type Played = Arc<Mutex<Vec<String>>>;

/// A sink that records the files a frame asked to play.
#[derive(Default)]
struct Recorder {
    played: Arc<Mutex<Vec<String>>>,
}

impl sound::Sink for Recorder {
    fn play(&self, path: PathBuf) {
        if let Ok(mut played) = self.played.lock() {
            played.push(
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
        }
    }
}

/// A one-card collection whose two sides name a sound each.
fn sound_fixture() -> Result<(Fixture, Played), String> {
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
    });
    let recorder = Recorder::default();
    let played = Arc::clone(&recorder.played);
    state.sound = sound::Player::with_sink(Arc::new(recorder));
    Ok((
        Fixture {
            dir,
            rt: runtime(state),
            deck: deck.id,
            cards,
        },
        played,
    ))
}

fn heard(played: &Played) -> Vec<String> {
    played.lock().map(|names| names.clone()).unwrap_or_default()
}

#[test]
fn a_card_shows_and_reveals_without_playing_its_sounds() -> Result<(), String> {
    let (mut f, played) = sound_fixture()?;
    start_review(&mut f);
    assert!(heard(&played).is_empty(), "the card appears silently");

    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    assert!(heard(&played).is_empty(), "the answer shows silently");

    press(&mut f.rt, Key::Text(String::from("r")), Mods::default());
    press(&mut f.rt, Key::Text(String::from("r")), Mods::default());
    for _ in 0..40 {
        f.rt.frame(0.25);
    }
    assert!(
        heard(&played).is_empty(),
        "hiding and revealing the answer again plays nothing"
    );
    Ok(())
}

#[test]
fn clicking_a_sound_row_plays_it_once() -> Result<(), String> {
    let (mut f, played) = sound_fixture()?;
    start_review(&mut f);
    assert!(heard(&played).is_empty(), "the card appears silently");

    click_key(&mut f.rt, "sound-question.mp3")?;
    for _ in 0..40 {
        f.rt.frame(0.25);
    }
    assert_eq!(
        heard(&played),
        ["question.mp3"],
        "one click plays the file once, and nothing repeats it"
    );

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(
        heard(&played),
        ["question.mp3", "question.mp3"],
        "a second click plays it again"
    );
    Ok(())
}

#[test]
fn a_sound_row_plays_from_the_add_preview() -> Result<(), String> {
    let (mut f, played) = sound_fixture()?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(super::STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, "[sound:question.mp3]");
    let before = heard(&played).len();

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(
        heard(&played).len(),
        before.saturating_add(1),
        "the preview row plays the sound the draft names"
    );
    Ok(())
}

#[test]
fn a_sound_row_plays_from_the_browse_detail() -> Result<(), String> {
    let (mut f, played) = sound_fixture()?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(super::STEP);
    expand_browse_decks(&mut f.rt)?;
    let before = heard(&played).len();

    click_key(&mut f.rt, "sound-question.mp3")?;
    assert_eq!(
        heard(&played).len(),
        before.saturating_add(1),
        "the detail row plays the sound the field names"
    );
    Ok(())
}
