//! Review screen: reveal and grade keys, study session lifecycle and
//! undo.

use super::{
    EPS, Fixture, Rt, STEP, assert_close, by_key, click_center, click_key,
    color_near, counting_seed, counting_seed_with, descendants, fields_seed,
    no_save, press, question_seed, runtime_at, seed, start_review,
    stats_descendants, stats_element, text, text_in, typing_seed,
};
use crate::theme::Space;
use crate::{
    app::{
        Action, Confirmation, State as AppState, ToastKind, UiAction, View,
        dispatch, display_key, keymap,
    },
    card_view,
    review::{self, Phase},
    theme,
};
use ranki_model::occlusion::{
    NormalizedRect, OcclusionMask, image_occlusion_fields,
};
use ranki_model::{
    CardQueue, DeckSettings, FilteredDeck, FilteredOrder, FilteredSearchTerm,
    Id, NewNote, Rating, StockModelKind,
};
use rune::{ElementInfo, Key, KeyEvent, Mods};
use std::time::{SystemTime, UNIX_EPOCH};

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
        state.options.shortcuts.insert(Action::Good.id(), "ctrl++");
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
    assert_eq!(display_key("ctrl++"), String::from("Ctrl++"));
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

#[test]
fn ctrl_z_puts_the_restored_card_back_on_the_stage() -> Result<(), String> {
    let mut f = fields_seed(&[
        ("[sound:first.mp3]", "Answer 0!"),
        ("[sound:second.mp3]", "Answer 1!"),
    ])?;
    still_motion(&mut f);
    start_review(&mut f);
    let first =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no first card")?;
    assert_stage_media(&f.rt)?;

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("3".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    let second = f.rt.state.review.current.as_ref().map(|card| card.id);
    assert_ne!(second, Some(first), "grading moves on to the next card");
    assert_stage_media(&f.rt)?;

    press(&mut f.rt, Key::Command('z'), Mods::default());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first)
    );
    assert_eq!(f.rt.state.review.phase, Phase::Question);
    assert_stage_media(&f.rt)?;
    Ok(())
}

#[test]
fn ctrl_z_walks_back_every_answer_in_a_row() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    still_motion(&mut f);
    start_review(&mut f);
    let before = f
        .cards
        .iter()
        .map(|id| {
            f.rt.state
                .store
                .card(*id)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| format!("no card {id}"))
        })
        .collect::<Result<Vec<_>, String>>()?;

    for staged in &before {
        assert_eq!(
            f.rt.state.review.current.as_ref().map(|card| card.id),
            Some(staged.id),
            "the session stages its cards in order"
        );
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        press(&mut f.rt, Key::Text("4".into()), Mods::default());
    }
    assert_eq!(f.rt.state.review.answered, 3);
    assert!(f.rt.state.review.current.is_none(), "the session ended");

    for (index, card) in before.iter().enumerate().rev() {
        press(&mut f.rt, Key::Command('z'), Mods::default());
        assert_eq!(
            f.rt.state.review.current.as_ref().map(|staged| staged.id),
            Some(card.id),
            "undo {index} misses the card it answered"
        );
        assert_eq!(f.rt.state.review.answered, index);
        let restored =
            f.rt.state
                .store
                .card(card.id)
                .map_err(|error| error.to_string())?
                .ok_or("no restored card")?;
        assert_eq!(restored.due, card.due);
        assert_eq!(restored.queue, card.queue);
    }
    let history =
        f.rt.state
            .store
            .review_history()
            .map_err(|error| error.to_string())?;
    assert_eq!(history, Vec::new(), "every review log is gone");
    assert_eq!(f.rt.state.review.phase, Phase::Question);
    Ok(())
}

#[test]
fn undo_keeps_one_copy_of_a_card_answered_twice() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    still_motion(&mut f);
    start_review(&mut f);
    let first =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no first card")?;
    let second = f
        .cards
        .iter()
        .copied()
        .find(|id| *id != first)
        .ok_or("no second card")?;

    // The lapsed card waits in a learning step, then graduates after the
    // other card, so the session holds two answers for it.
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("1".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(second)
    );
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first),
        "the lapsed card comes back"
    );
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert!(f.rt.state.review.current.is_none(), "the session ended");

    for _ in 0..3 {
        press(&mut f.rt, Key::Command('z'), Mods::default());
    }
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first)
    );
    assert_eq!(f.rt.state.review.answered, 0);
    let queued: Vec<Id> =
        f.rt.state.review.queue.iter().map(|card| card.id).collect();
    let pending: Vec<Id> =
        f.rt.state
            .review
            .pending
            .iter()
            .map(|card| card.id)
            .collect();
    assert!(
        !queued.contains(&first),
        "the restored card waits in the queue too: {queued:?}"
    );
    assert!(
        !pending.contains(&first),
        "the restored card waits in the pending steps too: {pending:?}"
    );
    assert_eq!(queued, vec![second]);
    Ok(())
}

#[test]
fn undo_returns_a_preview_card_to_its_session_step() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    still_motion(&mut f);
    let definition = FilteredDeck {
        reschedule: false,
        terms: vec![FilteredSearchTerm {
            search: String::from("is:new"),
            limit: 100,
            order: FilteredOrder::Due,
        }],
        ..FilteredDeck::default()
    };
    let (deck, gathered) =
        f.rt.state
            .store
            .create_filtered_deck("Preview", &definition, false)
            .map_err(|error| error.to_string())?;
    assert_eq!(gathered, 2, "the preview deck gathers both cards");
    f.rt.update(|state, tx| review::start(state, Some(deck), tx));
    assert_eq!(f.rt.state.view, View::Review);
    let first =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no first card")?;

    // Again keeps the preview card in the session, so the other card is next,
    // and the preview card returns after it.
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("1".into()), Mods::default());
    let second =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no second card")?;
    assert_ne!(second, first);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first),
        "the preview card comes back"
    );
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert!(f.rt.state.review.current.is_none(), "the session ended");

    for _ in 0..3 {
        press(&mut f.rt, Key::Command('z'), Mods::default());
    }
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first)
    );
    assert_eq!(f.rt.state.review.answered, 0);
    let queued: Vec<Id> =
        f.rt.state.review.queue.iter().map(|card| card.id).collect();
    let pending: Vec<Id> =
        f.rt.state
            .review
            .pending
            .iter()
            .map(|card| card.id)
            .collect();
    assert!(
        !queued.contains(&first),
        "the restored card waits in the queue too: {queued:?}"
    );
    assert!(
        !pending.contains(&first),
        "the restored card waits in the pending steps too: {pending:?}"
    );
    Ok(())
}

/// The sound files the cards in the undo test carry.
const SOUND_NAMES: [&str; 2] = ["first.mp3", "second.mp3"];

/// Asserts the drawn sound rows are the media of the card on the stage.
fn assert_stage_media(rt: &Rt) -> Result<(), String> {
    let staged = rt.state.review.question.as_ref().ok_or("no question")?;
    let mut expected: Vec<&str> = staged
        .media
        .iter()
        .map(|media| media.name.as_str())
        .collect();
    let elements = rt.elements();
    let mut drawn: Vec<&str> = elements
        .iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| element.text.as_deref())
        .filter(|text| SOUND_NAMES.contains(text))
        .collect();
    expected.sort_unstable();
    drawn.sort_unstable();
    assert_eq!(drawn, expected, "the stage draws the card's own media");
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
    let summary = by_key(&f.rt, "review-summary");
    text_in(&f.rt, "Studying complete", &summary);
    assert!(
        !f.rt.elements().into_iter().any(|element| {
            !element.exiting
                && element.text.as_deref() == Some("SESSION COMPLETE")
        }),
        "the heading replaces the overline"
    );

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
fn edit_card_opens_the_studied_card_in_the_form() -> Result<(), String> {
    let (mut f, _, sessions) = counting_seed(1)?;
    start_review(&mut f);
    let card = f.rt.state.review.current.clone().ok_or("no current card")?;

    click_key(&mut f.rt, "footer-Edit")?;
    assert_eq!(f.rt.state.view, View::AddCard);
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.text.as_deref() == Some("Question 0?")),
        "the form shows the studied card's front"
    );
    assert_eq!(
        f.rt.state.previous_view,
        View::Review,
        "leaving the form lands back on the session"
    );
    assert_eq!(sessions.ends(), 1, "the study session closes for the form");

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, " edited");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Review);
    assert!(
        f.rt.state.review.session_open,
        "saving reopens the study session"
    );
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|current| current.id),
        Some(card.id),
        "the edited card stays on the stage"
    );
    assert!(
        f.rt.elements().iter().any(
            |element| element.text.as_deref() == Some("Question 0? edited")
        ),
        "the stage draws the saved note"
    );
    let saved =
        f.rt.state
            .store
            .card(card.id)
            .map_err(|error| error.to_string())?
            .ok_or("the edited card is gone")?;
    let note =
        f.rt.state
            .store
            .note(saved.note_id)
            .map_err(|error| error.to_string())?
            .ok_or("the edited note is gone")?;
    assert_eq!(
        note.fields.first().map(String::as_str),
        Some("Question 0? edited"),
        "the form wrote back to the studied card's note"
    );
    Ok(())
}

#[test]
fn the_e_key_edits_the_studied_card_and_escape_returns_to_the_session()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);

    press(&mut f.rt, Key::Text("e".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::AddCard);
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.text.as_deref() == Some("Question 0?")),
        "the form holds the studied card"
    );

    press(&mut f.rt, Key::Escape, Mods::default());
    assert_eq!(f.rt.state.view, View::Review);
    Ok(())
}

#[test]
fn saving_an_edit_started_before_a_new_session_lands_in_that_session()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    start_review(&mut f);

    press(&mut f.rt, Key::Text("e".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::AddCard);

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenDecks, tx));
    start_review(&mut f);
    let studied = f.rt.state.review.current.as_ref().map(|card| card.id);
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::AddCard, "the edit is still open");

    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, " edited");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Review);
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        studied,
        "the running session keeps the card it was on"
    );
    Ok(())
}

#[test]
fn saving_an_edit_after_the_session_ended_lands_on_the_summary()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);

    press(&mut f.rt, Key::Text("e".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::AddCard);

    // Review the card to the summary while the edit stays open.
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenDecks, tx));
    start_review(&mut f);
    for _ in 0..3 {
        if f.rt.state.review.current.is_none() {
            break;
        }
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        press(&mut f.rt, Key::Text("4".into()), Mods::default());
    }
    assert!(f.rt.state.review.current.is_none(), "the session is done");

    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-field-0")?;
    text(&mut f.rt, " edited");
    f.rt.update(|state, tx| dispatch(state, UiAction::SaveNote, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Review);
    assert!(
        f.rt.elements().iter().any(|element| {
            !element.exiting && element.key.as_deref() == Some("review-summary")
        }),
        "a finished session shows its summary instead of a card"
    );
    Ok(())
}

/// A collection holding one image-occlusion card whose image is missing from
/// the media directory, so the stage draws the picture from its header alone.
fn occlusion_seed(viewport: (f32, f32)) -> Result<Fixture, String> {
    let mut f = seed(0, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::ImageOcclusion)
            .map_err(|error| error.to_string())?;
    let fields = image_occlusion_fields(
        "Label",
        "Back",
        "",
        "occlusion.png",
        &[OcclusionMask::rect(
            NormalizedRect {
                left: 0.1,
                top: 0.1,
                width: 0.2,
                height: 0.2,
            },
            1,
        )],
        false,
    );
    let deck = f.deck;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: deck,
            fields,
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
    let state = f.rt.state;
    f.rt = runtime_at(state, viewport);
    start_review(&mut f);
    Ok(f)
}

#[test]
fn an_occlusion_card_opens_for_editing_in_the_session() -> Result<(), String> {
    let mut f = occlusion_seed((1280.0, 800.0))?;
    assert!(
        f.rt.state.review.current.is_some(),
        "the occlusion card is on the stage"
    );

    press(&mut f.rt, Key::Text("e".into()), Mods::default());
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::AddCard, "the form opens the card");
    assert_eq!(
        f.rt.state.add.occlusion_image(),
        Some("occlusion.png"),
        "the form loads the picture the masks sit on"
    );
    assert_eq!(
        f.rt.state.add.occlusion_masks().len(),
        1,
        "the form loads every mask"
    );
    assert!(
        f.rt.elements().iter().any(|element| {
            !element.exiting && element.key.as_deref() == Some("io-mask-0")
        }),
        "the editor draws the loaded mask on its canvas"
    );
    Ok(())
}

/// The stock template's markup leaves lines of whitespace about the picture.
/// They draw nothing, so a short card shows whole without scrolling.
#[test]
fn an_occlusion_card_needs_no_scrolling_for_its_markup() -> Result<(), String> {
    for viewport in [(1280.0, 800.0), (390.0, 844.0)] {
        let mut f = occlusion_seed(viewport)?;
        assert_stage_fits(&f.rt, viewport, false);
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        assert_eq!(f.rt.state.review.phase, Phase::Answer);
        assert_stage_fits(&f.rt, viewport, true);
    }
    Ok(())
}

fn assert_stage_fits(rt: &Rt, viewport: (f32, f32), revealed: bool) {
    let stage = by_key(rt, "review-stage-scroll").rect;
    let content = by_key(rt, "review-stage-content").rect;
    assert!(
        content[3] <= stage[3] + EPS,
        "a {viewport:?} stage scrolls {}pt with revealed {revealed}",
        content[3] - stage[3]
    );
}

#[test]
fn the_footer_fits_every_window_width() -> Result<(), String> {
    for viewport in [
        (320.0, 480.0),
        (320.0, 568.0),
        (360.0, 640.0),
        (390.0, 844.0),
        (400.0, 800.0),
        (480.0, 800.0),
        (520.0, 800.0),
        (539.0, 800.0),
        (540.0, 800.0),
        (600.0, 800.0),
        (1280.0, 800.0),
    ] {
        let mut f = seed(1, no_save())?;
        let state = f.rt.state;
        f.rt = runtime_at(state, viewport);
        start_review(&mut f);
        assert_footer_fits(&f.rt);
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        press(&mut f.rt, Key::Text("3".into()), Mods::default());
        assert!(!f.rt.state.review.undo.is_empty(), "a grade can undo");
        assert_footer_fits(&f.rt);
    }
    Ok(())
}

/// Every footer action stays inside the page padding, side by side.
fn assert_footer_fits(rt: &Rt) {
    // The width the layout reported, not the one the test asked for: a host
    // that rounds or scales the window hands back a width of its own, and the
    // footer is laid out against that one.
    let width = rt.state.width;
    let actions = rt
        .elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .filter(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("footer-"))
        })
        .collect::<Vec<_>>();
    assert_eq!(actions.len(), 4, "the footer shows every action");
    let mut right_edge: f32 = 0.0;
    for action in &actions {
        let key = action.key.as_deref().map_or("", |key| key);
        let (x, w) = (action.rect[0], action.rect[2]);
        assert!(
            x >= theme::PAGE_X.px() - EPS,
            "{key} starts at {x}pt in a {width}pt window"
        );
        assert!(
            x + w <= width - theme::PAGE_X.px() + EPS,
            "{key} ends at {}pt in a {width}pt window",
            x + w
        );
        right_edge = right_edge.max(x + w);
    }
    assert_close(
        right_edge,
        width - theme::PAGE_X.px(),
        &format!("right edge in a {width}pt window"),
    );
}

/// The stage panel, whose key carries the card and the animation sequence.
fn stage_panel(rt: &Rt) -> Option<ElementInfo> {
    let digits = |value: &str| {
        !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
    };
    rt.elements().into_iter().find(|element| {
        element
            .key
            .as_deref()
            .and_then(|key| key.strip_prefix("review-stage-"))
            .is_some_and(|rest| {
                rest.split_once('-')
                    .is_some_and(|(card, seq)| digits(card) && digits(seq))
            })
    })
}

#[test]
fn a_long_question_shrinks_onto_the_stage() -> Result<(), String> {
    let prose = "the subjunctive mood survives in Spanish subordinate \
                 clauses after expressions of doubt, emotion, and unreal \
                 conditions because those contexts mark the clause as \
                 asserted by someone other than the speaker, which is why \
                 it disappeared from the same positions elsewhere. ";
    // The short one has room to spare, so measuring sizes it above the floor.
    // The long one leans on the floor, and still stays on the stage.
    let short = prose.to_owned();
    let long = prose.repeat(3);
    for viewport in [(1280.0, 800.0), (390.0, 844.0)] {
        for question in [&short, &long] {
            let mut f =
                question_seed(question, "Because those contexts mark it.")?;
            let state = f.rt.state;
            f.rt = runtime_at(state, viewport);
            start_review(&mut f);
            let panel = stage_panel(&f.rt).ok_or("the stage did not mount")?;
            let body = by_key(&f.rt, "review-question-body");
            let bottom = body.rect[1] + body.rect[3];
            let inner =
                panel.rect[1] + panel.rect[3] - theme::STAGE_PADDING.px();
            assert!(
                bottom <= inner + EPS,
                "{} chars run {}pt past the stage in a {viewport:?} window",
                question.chars().count(),
                bottom - inner
            );
        }
        let mut f = question_seed(&short, "Because those contexts mark it.")?;
        let state = f.rt.state;
        f.rt = runtime_at(state, viewport);
        start_review(&mut f);
        let drawn = descendants(&f.rt, "review-question-body")
            .iter()
            .filter_map(|element| element.text_style.as_ref())
            .map(|style| style.size)
            .fold(0.0_f32, f32::max);
        assert!(
            drawn > card_view::MIN_STAGE_TEXT_SIZE,
            "a question with room to spare draws at {drawn}pt in a \
             {viewport:?} window"
        );
    }
    Ok(())
}

/// One word wider than a phone's column fits at the desktop cap, so a stage
/// that kept the desktop size would stack it over several lines.
#[test]
fn a_long_word_stays_whole_on_a_phone() -> Result<(), String> {
    let mut f = question_seed("Elektrizitätswerk", "A power station")?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    start_review(&mut f);
    let body = by_key(&f.rt, "review-question-body");
    let drawn = descendants(&f.rt, "review-question-body")
        .iter()
        .filter_map(|element| element.text_style.as_ref())
        .map(|style| style.size)
        .fold(0.0_f32, f32::max);
    let lines = body.rect[3] / (drawn * 1.25).max(1.0);
    assert!(
        lines < 1.5,
        "the word draws at {drawn}pt over {lines} lines on a phone"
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

fn answer_fixture_at(
    count: usize,
    viewport: (f32, f32),
) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, viewport);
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

        let key = display_key(keymap::key(
            &f.rt.state.options.shortcuts,
            Action::for_rating(rating),
        ));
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
fn desktop_rating_cells_keep_their_keycaps() -> Result<(), String> {
    let mut f = answer_fixture_at(1, (1280.0, 800.0))?;
    for rating in [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy] {
        let cell =
            stats_element(&f.rt, &format!("review-rating-{}", rating.code()));
        let key = display_key(keymap::key(
            &f.rt.state.options.shortcuts,
            Action::for_rating(rating),
        ));
        assert!(
            stats_descendants(&f.rt, &cell)
                .iter()
                .any(|element| element.text.as_deref() == Some(key.as_str())),
            "desktop {rating:?} keeps its {key} keycap"
        );
    }

    f.rt.update(|state, _| {
        state.options.shortcuts.insert("good", "");
    });
    f.rt.frame(STEP);
    let cell =
        stats_element(&f.rt, &format!("review-rating-{}", Rating::Good.code()));
    assert!(
        !stats_descendants(&f.rt, &cell)
            .iter()
            .any(|element| element.text.as_deref() == Some("")),
        "a cleared rating draws no empty keycap"
    );
    Ok(())
}

/// Every shortcut badge the review screen owns, in the order it draws them.
fn shortcut_hints(rt: &Rt) -> Vec<String> {
    let mut hints = [
        Action::ShowAnswer,
        Action::EndSession,
        Action::Undo,
        Action::Shortcuts,
        Action::EditCard,
        Action::AddCard,
    ]
    .into_iter()
    .map(|action| keymap::hint(&rt.state, action))
    .collect::<Vec<_>>();
    hints.extend(
        [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
            .map(|rating| keymap::hint(&rt.state, Action::for_rating(rating))),
    );
    hints
}

fn drawn_text(rt: &Rt) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| element.text)
        .collect()
}

#[test]
fn mobile_review_draws_no_shortcut_hints() -> Result<(), String> {
    for viewport in [(412.0, 915.0), (620.0, 900.0)] {
        let (mut f, _calls, _sessions) = counting_seed(2)?;
        let state = f.rt.state;
        f.rt = runtime_at(state, viewport);
        start_review(&mut f);
        assert_eq!(f.rt.state.width, viewport.0, "the run uses {viewport:?}");
        let hints = shortcut_hints(&f.rt);
        assert_no_hints(&f.rt, &hints, "question");

        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        assert_eq!(f.rt.state.review.phase, Phase::Answer);
        assert_no_hints(&f.rt, &hints, "answer");

        press(&mut f.rt, Key::Text("3".into()), Mods::default());
        assert_eq!(f.rt.state.review.phase, Phase::Question);
        assert!(!f.rt.state.review.undo.is_empty(), "Undo is live");
        assert_no_hints(&f.rt, &hints, "the next question");
    }
    Ok(())
}

fn assert_no_hints(rt: &Rt, hints: &[String], phase: &str) {
    let drawn = drawn_text(rt);
    let viewport = (rt.state.width, rt.state.height);
    for hint in hints {
        assert!(
            !drawn.iter().any(|text| text == hint),
            "{viewport:?} draws the {hint} hint on {phase}"
        );
    }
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
        viewport_bottom - last >= Space::BLOCK.px(),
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
            >= Space::GUTTER.px() + Space::BLOCK.px(),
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

/// An equation wider than the stage shrinks into the card body instead of
/// spilling past its sides.
#[test]
fn a_wide_equation_stays_inside_the_card_body() -> Result<(), String> {
    for field in [
        "Die Menge aller Teilmengen<br>\\[P (M) = \\{A \\mid A \\subseteq M \\}\\]",
        // No break opportunity of its own, so wrapping has to split a token.
        "\\[\\displaystyle\\sum_{i=1}^{n}\\frac{1}{i^2}=\\frac{\\pi^2}{6}\\]",
    ] {
        assert_card_body_fits(field)?;
    }
    Ok(())
}

/// Puts `field` on the studied card and checks that nothing it draws leaves the
/// body.
fn assert_card_body_fits(field: &str) -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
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
    note.fields[0] = String::from(field);
    f.rt.state
        .store
        .update_note(&note, f.deck)
        .map_err(|error| error.to_string())?;
    start_review(&mut f);

    let body = by_key(&f.rt, "review-question-body").rect;
    let drawn = descendants(&f.rt, "review-question-body");
    assert!(!drawn.is_empty(), "the card body draws {field}");
    for element in drawn {
        let right = element.rect[0] + element.rect[2];
        assert!(
            element.rect[0] >= body[0] - EPS
                && right <= body[0] + body[2] + EPS,
            "{field} spills past the body {:?}: {:?} key {:?}",
            body,
            element.rect,
            element.key
        );
        // A box that is capped without wrapping still lays its line out at the
        // natural width, and the glyphs run past the box.
        let line = element.text_size.map_or(0.0, |size| size[0]);
        assert!(
            line <= body[2] + EPS,
            "{field} lays out {line} points of text in a {} point body",
            body[2]
        );
    }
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

#[test]
fn the_study_top_bar_explains_its_progress() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    start_review(&mut f);
    let bar = by_key(&f.rt, "review-progress");
    assert_eq!(
        bar.help.as_deref(),
        Some("How much of this session's queue you have answered."),
        "the progress bar says what it tracks"
    );
    Ok(())
}

/// A collection of two-step cards plus one card on a deck with a single step.
fn seed_one_step_card(count: usize) -> Result<(Fixture, Id), String> {
    let mut f = seed(count, no_save())?;
    let quick =
        f.rt.state
            .store
            .create_deck("Quick")
            .map_err(|error| error.to_string())?;
    let settings = DeckSettings {
        learning_steps: vec![10.0],
        ..DeckSettings::default()
    };
    f.rt.state
        .store
        .write_deck_settings(quick.id, &settings)
        .map_err(|error| error.to_string())?;
    let model_id = f.rt.state.models[0].id;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id,
            deck_id: quick.id,
            fields: vec!["Quick?".to_owned(), "Quick!".to_owned()],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
    Ok((f, quick.id))
}

/// A review card's four intervals, computed the way the session should.
fn previews_for(
    state: &AppState,
    card: &ranki_model::Card,
) -> ([i32; 4], [i32; 4]) {
    let now: i64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        .try_into()
        .expect("time fits");
    let timing = state.store.timing(now).expect("collection timing");
    let last = state.store.last_review_secs(card.id).expect("last review");
    let deck_aware = ranki_core::scheduler_for_card(
        &state.scheduler,
        state.store.as_ref(),
        card,
        &timing,
    )
    .preview_all_timed(card, &timing, last);
    let global = state.scheduler.preview_all_timed(card, &timing, last);
    (deck_aware, global)
}

#[test]
fn review_previews_follow_the_deck_preset() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let deck = f.deck;
    let settings = DeckSettings {
        desired_retention: 0.7,
        ..DeckSettings::default()
    };
    f.rt.state
        .store
        .write_deck_settings(deck, &settings)
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
    start_review(&mut f);

    let card =
        f.rt.state
            .review
            .current
            .clone()
            .ok_or("no card on stage")?;
    let (deck_aware, global) = previews_for(&f.rt.state, &card);
    assert_eq!(
        f.rt.state.review.previews, deck_aware,
        "the stage schedules with the deck preset"
    );
    assert!(
        f.rt.state.review.previews[3] > global[3],
        "0.7 pushes Easy past the 0.9 the preset overrides: {} vs {}",
        f.rt.state.review.previews[3],
        global[3]
    );
    let easy = f.rt.state.review.previews[3];

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    let graded =
        f.rt.state
            .store
            .card(card.id)
            .map_err(|error| error.to_string())?
            .ok_or("graded card is gone")?;
    assert_eq!(
        graded.interval, easy,
        "grading keeps the interval the stage previewed"
    );
    Ok(())
}

#[test]
fn progress_counts_the_grades_each_card_needs() -> Result<(), String> {
    let (mut f, quick) = seed_one_step_card(2)?;
    still_motion(&mut f);
    f.rt.update(|state, tx| review::start(state, None, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Review);
    assert_eq!(
        f.rt.state.review.session_weight, 5,
        "two grades for each two-step card, one for the single-step card"
    );
    assert_bar(&f.rt, 0.0, "no grades yet");

    let mut done = 0.0_f32;
    while let Some(card) = f.rt.state.review.current.clone() {
        done += if card.deck_id == quick { 1.0 } else { 2.0 } / 5.0;
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        press(&mut f.rt, Key::Text("4".into()), Mods::default());
        assert_bar(
            &f.rt,
            done,
            "Easy moves the bar by the grades the card needed",
        );
    }
    assert_bar(&f.rt, 1.0, "a finished session fills it");
    Ok(())
}

#[test]
fn repeating_again_leaves_the_progress_bar_alone() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    still_motion(&mut f);
    start_review(&mut f);
    assert_eq!(f.rt.state.review.session_weight, 4);

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_bar(&f.rt, 0.5, "one two-step card is out");

    for _ in 0..3 {
        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        press(&mut f.rt, Key::Text("1".into()), Mods::default());
        assert_bar(&f.rt, 0.5, "Again keeps the card today and the bar still");
    }
    assert_eq!(f.rt.state.review.answered, 4);

    press(&mut f.rt, Key::Command('z'), Mods::default());
    assert_bar(&f.rt, 0.5, "an undone repeat changes nothing");

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_bar(&f.rt, 1.0, "the last card fills the bar");
    Ok(())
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
fn ctrl_z_restores_a_suspended_card_and_its_bar() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    still_motion(&mut f);
    start_review(&mut f);
    let first = f.cards[0];

    press(&mut f.rt, Key::Text("@".into()), shift());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(f.cards[1])
    );

    press(&mut f.rt, Key::Command('z'), Mods::default());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first),
        "the suspended card is back on stage"
    );
    assert_eq!(stored_queue(&f.rt, first)?, CardQueue::New);
    assert_eq!(
        f.rt.state.review.queue.front().map(|card| card.id),
        Some(f.cards[1]),
        "the card it displaced returned to the queue"
    );
    assert_bar(&f.rt, 0.0, "the bar is back where it was");
    Ok(())
}

#[test]
fn the_suspend_and_bury_keys_come_from_the_shortcut_table() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, _| {
        state.options.shortcuts.insert(Action::Suspend.id(), "x");
        state.options.shortcuts.insert(Action::Bury.id(), "shift+y");
    });
    still_motion(&mut f);
    start_review(&mut f);
    let first = f.cards[0];

    press(&mut f.rt, Key::Text("@".into()), shift());
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(first),
        "@ no longer suspends with x configured"
    );

    press(&mut f.rt, Key::Text("x".into()), Mods::default());
    assert_eq!(stored_queue(&f.rt, first)?, CardQueue::Suspended);

    let second = f.cards[1];
    press(
        &mut f.rt,
        Key::Text("y".into()),
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(stored_queue(&f.rt, second)?, CardQueue::ManuallyBuried);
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
fn a_typing_answer_that_matches_shows_one_line() -> Result<(), String> {
    let mut f = typing_seed()?;
    start_review(&mut f);
    text(&mut f.rt, "Paris");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    assert!(
        f.rt.elements()
            .iter()
            .all(|element| element.key.as_deref() != Some("typeans-typed")),
        "a matching answer needs no second line"
    );
    assert_eq!(
        by_key(&f.rt, "typeans-expected").text.as_deref(),
        Some("Paris")
    );
    Ok(())
}

#[test]
fn revealing_an_empty_typing_answer_shows_the_expected_one()
-> Result<(), String> {
    let mut f = typing_seed()?;
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(
        f.rt.state.review.typed.text, " ",
        "space types in the box, as in Anki"
    );
    assert_eq!(
        f.rt.state.review.phase,
        Phase::Question,
        "space does not reveal while the box has the keyboard"
    );
    f.rt.state.review.typed = rune::TextEdit::new("");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    assert!(
        f.rt.elements()
            .iter()
            .all(|element| element.key.as_deref() != Some("typeans-typed")),
        "nothing was typed, so only the answer shows"
    );
    assert_eq!(
        by_key(&f.rt, "typeans-expected").text.as_deref(),
        Some("Paris")
    );
    Ok(())
}

#[test]
fn toggling_back_to_the_question_keeps_the_typed_answer() -> Result<(), String>
{
    let mut f = typing_seed()?;
    start_review(&mut f);
    text(&mut f.rt, "Pariss");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    press(&mut f.rt, Key::Text("r".into()), Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Question);
    assert_eq!(
        f.rt.state.review.typed.text, "Pariss",
        "toggling back keeps the typed answer"
    );
    assert!(
        f.rt.state.review.typed.focused,
        "toggling back asks for the box again"
    );
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    assert_eq!(
        by_key(&f.rt, "typeans-typed").text.as_deref(),
        Some("Pariss"),
        "the comparison still uses what was typed"
    );
    Ok(())
}

#[test]
fn the_answer_box_stays_above_the_soft_keyboard() -> Result<(), String> {
    const PHONE: (f32, f32) = (390.0, 844.0);
    const KEYBOARD: f32 = 320.0;
    let mut f = typing_seed()?;
    f.rt.set_viewport(PHONE, 1.0);
    still_motion(&mut f);
    start_review(&mut f);

    f.rt.set_keyboard_inset(KEYBOARD);
    for _ in 0..30 {
        f.rt.frame(1.0 / 60.0);
    }
    let input = by_key(&f.rt, "review-typeans-input");
    let bottom = input.visible[1] + input.visible[3];
    assert!(
        bottom <= PHONE.1 - KEYBOARD + 0.5,
        "the answer box stays above the keyboard: {:?}",
        input.visible
    );
    assert!(
        input.visible[3] > 20.0,
        "the box keeps enough of itself to read: {:?}",
        input.visible
    );
    Ok(())
}

#[test]
fn a_card_without_the_filter_has_no_answer_box() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    assert!(
        f.rt.elements()
            .iter()
            .all(|element| element.key.as_deref()
                != Some("review-typeans-input")),
        "a basic card asks for nothing"
    );
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    assert!(
        f.rt.elements()
            .iter()
            .all(|element| element.key.as_deref() != Some("typeans-expected")),
        "a basic card compares nothing"
    );
    Ok(())
}

/// Every element below `key`, with itself.
fn subtree(rt: &Rt, key: &str) -> Vec<ElementInfo> {
    let root = by_key(rt, key);
    let prefix = format!("{}/", root.path);
    rt.elements()
        .into_iter()
        .filter(|element| {
            element.path == root.path || element.path.starts_with(&prefix)
        })
        .collect()
}

/// Holds the stage to one card on the frame it lands: nothing below it is part
/// way through a fade, and nothing the stage left behind is still drawn in the
/// place it stood.
fn assert_lands_whole(rt: &Rt) -> Result<(), String> {
    let panel = stage_panel(rt).ok_or("the stage did not mount")?;
    let [x, y, width, height] = panel.rect;
    let leftover: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|element| {
            if !element.exiting || element.opacity <= 0.0 {
                return false;
            }
            let [left, top, w, h] = element.rect;
            let (cx, cy) = (left + w * 0.5, top + h * 0.5);
            cx >= x && cx <= x + width && cy >= y && cy <= y + height
        })
        .map(|element| format!("{:?} {:?}", element.key, element.text))
        .collect();
    assert!(
        leftover.is_empty(),
        "the last card is still drawn under this one: {leftover:?}"
    );

    let Some(key) = panel.key.as_deref() else {
        return Err(String::from("the stage carries no key"));
    };
    for element in subtree(rt, key) {
        // rune-kit's scroll bar keeps transparent press targets over its track:
        // invisible hit areas, not something the stage draws.
        if matches!(element.key.as_deref(), Some("press-strip" | "press-hover"))
        {
            continue;
        }
        assert_eq!(
            element.opacity, 1.0,
            "{:?} {:?} arrives part way through a fade",
            element.key, element.text
        );
    }
    Ok(())
}

/// Whether `key`'s element is drawn on this frame.
fn drawn(rt: &Rt, key: &str) -> bool {
    rt.elements().into_iter().any(|element| {
        element.opacity > 0.0
            && element.key.as_deref().is_some_and(|held| held == key)
    })
}

#[test]
fn the_next_card_lands_whole_where_the_last_one_stood() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.set_system_reduced_motion(false);
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    let first =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no first card")?;

    // The grade and the undo that puts the card back both move the stage to
    // another card in one commit.
    let staged = |rt: &Rt| -> Result<Id, String> {
        rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or_else(|| String::from("no card on the stage"))
    };
    let mut previous = first;
    for (label, key, mods) in [
        ("grade", Key::Text("4".into()), Mods::default()),
        (
            "undo",
            Key::Text("z".into()),
            Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
        ),
    ] {
        f.rt.key(KeyEvent { key, mods });
        f.rt.frame(0.016);
        assert_lands_whole(&f.rt)?;

        let current = staged(&f.rt)?;
        assert_ne!(current, previous, "{label} did not move the stage");
        previous = current;

        // The rating row that graded the card gives its box to the reveal
        // button for the next one, and neither crosses with the other.
        for code in 1..=4 {
            assert!(
                !drawn(&f.rt, &format!("review-rating-{code}")),
                "{label}: the rating row is still drawn"
            );
        }
        assert!(drawn(&f.rt, "review-reveal"), "{label}: no reveal button");
    }
    Ok(())
}

/// An anchor inside card text reads as its words and opens its address in the
/// system's browser.
#[test]
fn a_link_in_a_card_opens_its_address() -> Result<(), String> {
    let mut f = question_seed(
        "Read <a href=\"https://docs.ankiweb.net\">the Anki manual</a>.",
        "back",
    )?;
    start_review(&mut f);

    let link = f
        .rt
        .elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.role == "link"
                && element.key.as_deref() == Some("https://docs.ankiweb.net")
        })
        .ok_or("the card draws no link")?;
    assert_eq!(link.label.as_deref(), Some("the Anki manual"));
    let shown =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.text.as_deref() == Some("Read the Anki manual.")
            })
            .ok_or("the card still shows the anchor's tags")?;

    click_center(&mut f.rt, link.rect);
    assert_eq!(
        f.rt.take_url_requests(),
        ["https://docs.ankiweb.net"],
        "the press opens the address"
    );
    assert_eq!(
        f.rt.state.review.phase,
        Phase::Question,
        "the link takes the press, so the answer stays hidden"
    );
    assert!(shown.rect[2] > 0.0);
    Ok(())
}
