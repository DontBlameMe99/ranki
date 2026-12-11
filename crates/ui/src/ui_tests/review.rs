//! Review screen: reveal and grade keys, study session lifecycle and
//! undo.

use super::{
    Fixture, Rt, STEP, by_key, counting_seed, no_save, press, seed,
    start_review, text, typing_seed,
};
use crate::{
    app::{Action, View},
    browse::Queue,
    review::{self, Phase},
};
use ranki_model::{CardQueue, Id, Rating};
use rune::{Key, Mods};

#[test]
fn space_and_enter_reveal_and_number_keys_grade_cards() -> Result<(), String> {
    let mut f = seed(4, no_save())?;
    start_review(&mut f);
    assert_eq!(f.rt.state.view, View::Review);
    assert_eq!(
        f.rt.state.review.session_weight, 8,
        "four new cards take two grades each"
    );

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
        state.options.shortcuts.insert(Action::Good.id(), "g");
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
fn a_preset_write_beside_the_window_reloads_instead_of_blocking_study()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    // The startup optimizer writes fitted weights into the presets on its own
    // connection while the window is open. That write bumps the collection
    // stamp just like an outside edit would.
    let deck = f.deck;
    f.rt.update(|state, _| {
        let mut presets = state
            .store
            .deck_presets()
            .expect("presets load for the simulated optimizer write");
        let preset = presets.pop().expect("a preset exists to write");
        state
            .store
            .write_preset(&preset)
            .expect("the preset write lands");
        state
            .store
            .rename_deck(deck, "Renamed beside the window")
            .expect("the rename lands");
    });
    // Stamp checks run once a second of frame clock.
    for _ in 0..10 {
        f.rt.frame(STEP);
    }
    assert!(
        !f.rt
            .state
            .toasts
            .iter()
            .any(|toast| toast.text.contains("outside Ranki")),
        "no error toast for a write from beside the window: {:?}",
        f.rt.state.toasts
    );
    assert!(
        f.rt.state
            .decks
            .iter()
            .any(|deck| deck.name == "Renamed beside the window"),
        "the reload refreshed the deck cache"
    );
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.phase,
        Phase::Answer,
        "space still reveals"
    );
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1, "grading still works");
    Ok(())
}

#[test]
fn ctrl_z_restores_the_graded_card_and_counters() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let card_id = f.cards[0];
    still_motion(&mut f);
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
    assert_bar(&f.rt, 1.0, "one card finished the session");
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
    assert_bar(&f.rt, 0.0, "undo empties the bar again");
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(card_id)
    );
    Ok(())
}

/// With writes on the worker, a grade shows at once and its undo names the
/// log the worker made once that report lands.
#[test]
fn a_worker_grade_advances_at_once_and_undoes_after_it_lands()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let path = f.rt.state.options.paths.collection.clone();
    f.rt.state.browse.queue = Queue::background(&path);
    let card_id = f.cards[0];
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.answered, 1,
        "the session already advanced"
    );
    for _ in 0..200 {
        f.rt.frame(STEP);
        if f.rt.state.browse.queue.pending() == 0 {
            break;
        }
    }
    assert_eq!(f.rt.state.browse.queue.pending(), 0, "the write landed");
    let history =
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?;
    assert_eq!(history.len(), 1);
    assert!(
        matches!(
            f.rt.state.review.undo.last(),
            Some(review::UndoEntry::Grade { revlog_id, .. }) if *revlog_id != 0
        ),
        "the undo entry names the landed log"
    );
    press(&mut f.rt, Key::Command('z'), Mods::default());
    for _ in 0..200 {
        f.rt.frame(STEP);
        if f.rt.state.browse.queue.pending() == 0 {
            break;
        }
    }
    assert_eq!(
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?,
        Vec::new(),
        "the undo deleted the landed log"
    );
    assert_eq!(f.rt.state.review.answered, 0);
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(card_id)
    );
    Ok(())
}

/// When the worker cannot land a grade, the session still advanced and the
/// failure arrives as a loud toast instead of silence.
#[test]
fn a_failed_worker_grade_reports_loudly_after_advancing() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    // A directory where the collection file should be: the worker cannot
    // open it, so its write fails.
    let blocked = f.dir.path().to_path_buf();
    f.rt.state.browse.queue = Queue::background(&blocked);
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    // The blocked write fails fast, so by the time the press frame ran
    // the grade is already given back. The pump below only waits for the
    // toast to be read.
    for _ in 0..200 {
        f.rt.frame(STEP);
        if f.rt.state.browse.queue.pending() == 0
            && f.rt
                .state
                .toasts
                .iter()
                .any(|toast| toast.text.starts_with("Could not"))
        {
            break;
        }
    }
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text.starts_with("Could not save review:")),
        "the failed write reported loudly: {:?}",
        f.rt.state.toasts
    );
    assert_eq!(
        f.rt.state.review.answered, 0,
        "the failed grade stopped counting"
    );
    assert!(
        f.rt.state
            .review
            .current
            .as_ref()
            .is_some_and(|card| card.id == f.cards[0]),
        "the card is staged again for another try"
    );
    assert!(
        f.rt.state.review.undo.is_empty(),
        "the failed grade left no undo entry"
    );
    Ok(())
}

/// When the worker cannot land an undo, the grade it tried to reverse is
/// given back: counters, stage, and the undo entry itself.
#[test]
fn a_failed_undo_gives_the_grade_back() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let card_id = f.cards[0];
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    let blocked = f.dir.path().to_path_buf();
    f.rt.state.browse.queue = Queue::background(&blocked);
    press(&mut f.rt, Key::Command('z'), Mods::default());
    for _ in 0..200 {
        f.rt.frame(STEP);
        if f.rt.state.browse.queue.pending() == 0
            && f.rt
                .state
                .toasts
                .iter()
                .any(|toast| toast.text.starts_with("Could not"))
        {
            break;
        }
    }
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text.starts_with("Could not undo:")),
        "the failed undo reported loudly: {:?}",
        f.rt.state.toasts
    );
    assert_eq!(f.rt.state.review.answered, 1, "the grade counts again");
    assert!(
        matches!(
            f.rt.state.review.undo.last(),
            Some(review::UndoEntry::Grade { .. })
        ),
        "the undo entry came back"
    );
    assert_ne!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(card_id),
        "the card left the stage again"
    );
    assert_eq!(
        f.rt.state
            .store
            .review_history()
            .map_err(|e| e.to_string())?
            .len(),
        1,
        "the log the undo meant to delete is still there"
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

/// Turns motion off so the progress bar lands on its target width in a frame.
fn still_motion(f: &mut Fixture) {
    f.rt.update(|state, _| state.options.reduce_motion = Some(true));
    f.rt.frame(0.0);
}

/// Asserts the share of the top bar's progress bar that is filled.
fn assert_bar(rt: &Rt, share: f32, what: &str) {
    let track = by_key(rt, "review-progress").rect[2];
    let fill = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("review-progress-fill"))
        .map_or(0.0, |element| element.rect[2]);
    let expected = track * share;
    assert!(
        (fill - expected).abs() <= 0.5,
        "{what}: expected {expected} of {track} points filled, got {fill}"
    );
}

/// Shift held: what a US keyboard sends for `@` with the 2 key.
fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

/// The queue one card is stored in.
fn stored_queue(rt: &Rt, id: Id) -> Result<CardQueue, String> {
    rt.state
        .store
        .card(id)
        .map_err(|error| error.to_string())?
        .map(|card| card.queue)
        .ok_or_else(|| format!("missing card {id}"))
}

#[test]
fn suspend_and_bury_keys_take_the_card_out_of_the_queue() -> Result<(), String>
{
    let mut f = seed(3, no_save())?;
    still_motion(&mut f);
    start_review(&mut f);
    assert_eq!(f.rt.state.review.session_weight, 6);

    press(&mut f.rt, Key::Text("@".into()), shift());
    assert_eq!(stored_queue(&f.rt, f.cards[0])?, CardQueue::Suspended);
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(f.cards[1]),
        "the next card comes on stage"
    );
    assert_bar(&f.rt, 2.0 / 6.0, "the suspended card left the bar");

    press(&mut f.rt, Key::Text("-".into()), Mods::default());
    assert_eq!(stored_queue(&f.rt, f.cards[1])?, CardQueue::ManuallyBuried);
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(f.cards[2]),
        "the third card comes on stage"
    );
    assert_bar(&f.rt, 4.0 / 6.0, "the buried card left the bar");

    let history =
        f.rt.state
            .store
            .review_history()
            .map_err(|error| error.to_string())?;
    assert_eq!(history, Vec::new(), "neither action writes a review log");
    assert_eq!(f.rt.state.review.answered, 0);
    Ok(())
}

#[test]
fn a_typing_card_takes_an_answer_and_compares_it_on_reveal()
-> Result<(), String> {
    let mut f = typing_seed()?;
    start_review(&mut f);
    assert_eq!(f.rt.state.review.phase, Phase::Question);
    assert!(
        by_key(&f.rt, "review-typeans-input").focused,
        "the answer box takes the keyboard, as Anki's does"
    );

    text(&mut f.rt, "Pariss");
    assert_eq!(
        f.rt.state.review.typed.text, "Pariss",
        "the box takes typing"
    );
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    assert_eq!(f.rt.state.review.answered, 0, "revealing is not a grade");
    assert_eq!(
        by_key(&f.rt, "typeans-typed").text.as_deref(),
        Some("Pariss"),
        "the typed answer is shown"
    );
    assert_eq!(
        by_key(&f.rt, "typeans-expected").text.as_deref(),
        Some("Paris"),
        "the expected answer is shown under it"
    );
    assert!(
        !f.rt.state.review.typed.focused,
        "the box goes away with the question"
    );

    press(&mut f.rt, Key::Text("3".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1, "grading stays manual");
    Ok(())
}
