use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

use super::{
    Fixture, Rt, STEP, by_key, no_save, press, seed, start_review, text,
    typing_seed,
};
use crate::{
    app::{Action, UiAction, View, dispatch},
    browse::Queue,
    review::{self, Phase},
    theme,
};
use ranki_model::{CardQueue, Id, Rating};
use rune::{Key, Mods, render::KIND_IMAGE};

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "default grade keys plus the configured-key scenario read as one grading flow"
)]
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
    {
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
    }
    Ok(())
}

#[test]
fn a_preset_write_beside_the_window_reloads_instead_of_blocking_study()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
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
    for _ in 0..10 {
        f.rt.frame(STEP);
    }
    assert!(
        !f.rt
            .state
            .toasts
            .entries()
            .iter()
            .any(|toast| toast.options.text.contains("outside Ranki")),
        "no error toast for a write from beside the window: {:?}",
        f.rt.state.toasts.entries()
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

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "worker grade success and both failure paths share one scenario sequence"
)]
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
    let mut f = seed(1, no_save())?;
    let blocked = f.dir.path().to_path_buf();
    f.rt.state.browse.queue = Queue::background(&blocked);
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    for _ in 0..200 {
        f.rt.frame(STEP);
        if f.rt.state.browse.queue.pending() == 0
            && f.rt
                .state
                .toasts
                .entries()
                .iter()
                .any(|toast| toast.options.text.starts_with("Could not"))
        {
            break;
        }
    }
    assert!(
        f.rt.state.toasts.entries().iter().any(|toast| toast
            .options
            .text
            .starts_with("Could not save review:")),
        "the failed write reported loudly: {:?}",
        f.rt.state.toasts.entries()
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
                .entries()
                .iter()
                .any(|toast| toast.options.text.starts_with("Could not"))
        {
            break;
        }
    }
    assert!(
        f.rt.state
            .toasts
            .entries()
            .iter()
            .any(|toast| toast.options.text.starts_with("Could not undo:")),
        "the failed undo reported loudly: {:?}",
        f.rt.state.toasts.entries()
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

fn still_motion(f: &mut Fixture) {
    f.rt.update(|state, _| state.options.reduce_motion = Some(true));
    f.rt.frame(0.0);
}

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

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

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

#[test]
fn a_math_question_fits_without_scrolling() -> Result<(), String> {
    let front = r"Let A and B be two finite sets, and let \(f \subseteq A \times B\) be a left-total relation. What is \(f\)?";
    let back = "A function from A to B";
    for viewport in [(1280.0, 800.0), (390.0, 844.0)] {
        let mut f = super::question_seed(front, back)?;
        let state = f.rt.state;
        f.rt = super::runtime_at(state, viewport);
        let decoded = install_image_cache(&mut f.rt);
        start_review(&mut f);
        settle_images(&mut f.rt, &decoded, 2)?;
        assert_stage_fits(&f.rt, viewport, false);
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        assert_stage_fits(&f.rt, viewport, true);
    }
    Ok(())
}

fn install_image_cache(rt: &mut Rt) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    let waker: rune::Waker = Arc::new(move || {
        let _ = tx.send(());
    });
    rt.update(|state, _| {
        state.images = Some(rune::ImageCache::new(waker));
    });
    rx
}

fn settle_images(
    rt: &mut Rt,
    decoded: &mpsc::Receiver<()>,
    expected: usize,
) -> Result<(), String> {
    for _ in 0..80 {
        let drawn = rt
            .instances
            .iter()
            .filter(|instance| instance.params[1] == KIND_IMAGE)
            .count();
        if drawn >= expected {
            return Ok(());
        }
        let _ = decoded.recv_timeout(Duration::from_millis(50));
        rt.frame(STEP);
    }
    Err(format!(
        "waited for {expected} decoded inline math images, saw {}",
        rt.instances
            .iter()
            .filter(|instance| instance.params[1] == KIND_IMAGE)
            .count()
    ))
}

fn assert_stage_fits(rt: &Rt, viewport: (f32, f32), revealed: bool) {
    let stage = by_key(rt, "review-stage-scroll").rect;
    let content = by_key(rt, "review-stage-content").rect;
    assert!(
        content[3] <= stage[3] + 0.01,
        "a {viewport:?} stage scrolls {}pt with revealed {revealed}",
        content[3] - stage[3]
    );
}
#[test]
fn a_tall_answer_reveals_from_its_start() -> Result<(), String> {
    let answer = "long word ".repeat(200);
    let mut f = super::question_seed("front", &answer)?;
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    let stage = by_key(&f.rt, "review-stage-scroll").rect;
    let revealed = by_key(&f.rt, "review-answer").rect;
    let margin = theme::Space::BLOCK.px();
    assert!(
        (revealed[1] - (stage[1] + margin)).abs() <= 1.0,
        "a tall answer starts {margin}pt below the stage top: answer top {}, stage top {}",
        revealed[1],
        stage[1]
    );
    Ok(())
}
#[test]
fn a_media_question_fits_without_scrolling() -> Result<(), String> {
    let front = "<video src=\"clip.mp4\"></video><audio src=\"tone.mp3\"></audio>The subjunctive mood survives in subordinate clauses.";
    for viewport in [(1280.0, 800.0), (390.0, 844.0)] {
        let mut f = super::question_seed(front, "answer")?;
        let state = f.rt.state;
        f.rt = super::runtime_at(state, viewport);
        start_review(&mut f);
        assert_stage_fits(&f.rt, viewport, false);
        for key in ["video-clip.mp4", "sound-tone.mp3"] {
            let row = by_key(&f.rt, key).rect;
            assert!(
                row[3] >= 56.0 && row[2] >= 160.0,
                "{viewport:?} {key} draws at {}x{}, large enough to read and press",
                row[2],
                row[3]
            );
        }
    }
    Ok(())
}

#[test]
fn studying_keeps_the_screen_awake_only_with_a_card_on_stage()
-> Result<(), String> {
    let mut caught_up = seed(0, no_save())?;
    start_review(&mut caught_up);
    assert_eq!(caught_up.rt.state.view, View::Review);
    assert!(!caught_up.rt.state.studying());

    let mut f = seed(1, no_save())?;
    assert!(!f.rt.state.studying());
    start_review(&mut f);
    assert!(f.rt.state.studying());
    f.rt.update(|state, tx| {
        dispatch(state, &UiAction::EndSession, tx);
    });
    f.rt.frame(STEP);
    assert!(!f.rt.state.studying());
    Ok(())
}
