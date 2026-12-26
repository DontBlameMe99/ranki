use super::{
    Rt, STEP, by_key, click_key, click_key_with, click_label,
    expand_browse_decks, fields_seed, no_save, press, row_count, seed, text,
    text_in,
};
use crate::{
    app::{Confirmation, ToastKind, UiAction, View, dispatch},
    browse::{self, QueryResult},
};
use ranki_model::StockModelKind;
use rune::{Key, Mods};
use std::fs;

fn settle_hits(rt: &mut Rt, text: &str) -> usize {
    for _ in 0..40 {
        let now = rt.state.clock + 0.05;
        rt.update(|state, tx| {
            browse::tick(state, now, tx);
        });
        rt.frame(0.05);
        if rt.state.browse.query.as_deref() == Some(text)
            && !rt.state.browse.loading
        {
            break;
        }
    }
    assert_eq!(
        rt.state.browse.query.as_deref(),
        Some(text),
        "the query commits"
    );
    rt.state.browse.hits.len()
}
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "search typing plus the stale-generation scenario read as one browse search flow"
)]
fn typing_in_browse_search_filters_rows() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    assert_eq!(f.rt.state.browse.hits.len(), 2);
    assert_eq!(row_count(&f.rt, "browse-row-"), 2);

    let selected = f.rt.state.browse.selection.primary().copied();
    press(&mut f.rt, Key::Down, Mods::default());
    let down = f.rt.state.browse.selection.primary().copied();
    assert_ne!(down, selected, "Down selects the next card");
    press(&mut f.rt, Key::Up, Mods::default());
    assert_eq!(
        f.rt.state.browse.selection.primary().copied(),
        selected,
        "Up restores it"
    );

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
    {
        let mut f = seed(3, no_save())?;
        f.rt.update(|state, tx| state.goto(View::Browse, tx));
        f.rt.frame(STEP);
        let original = f.rt.state.browse.hits.len();
        f.rt.update(|state, tx| {
            dispatch(state, &UiAction::ClearBrowseSearch, tx);
        });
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
    }
    {
        let mut f = seed(2, no_save())?;
        f.rt.update(|state, tx| state.goto(View::Browse, tx));
        f.rt.frame(STEP);
        expand_browse_decks(&mut f.rt)?;
        assert_eq!(f.rt.state.browse.hits.len(), 2);
        let note =
            f.rt.state
                .store
                .card(f.cards[0])
                .map_err(|error| error.to_string())?
                .ok_or("no seeded card")?
                .note_id;
        f.rt.state
            .store
            .edit_note_tags(
                &[note],
                &ranki_model::TagEdit::adding(&[String::from("vermouth")]),
            )
            .map_err(|error| error.to_string())?;
        click_key(&mut f.rt, "browse-search")?;
        text(&mut f.rt, "vermouth");
        assert_eq!(
            settle_hits(&mut f.rt, "vermouth"),
            1,
            "a tag finds its card"
        );
        f.rt.update(|state, _| {
            state.browse.search = rune::TextEdit::new("Seeded");
        });
        assert_eq!(
            settle_hits(&mut f.rt, "Seeded"),
            2,
            "a deck name finds its cards"
        );
        f.rt.update(|state, _| {
            state.browse.search = rune::TextEdit::new("basic");
        });
        assert_eq!(
            settle_hits(&mut f.rt, "basic"),
            2,
            "a note type finds its cards"
        );
    }
    Ok(())
}

#[test]
fn browse_ten_thousand_cards_stays_virtual() -> Result<(), String> {
    let mut f = seed(10_000, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    assert_eq!(f.rt.state.browse.hits.len(), 10_000);
    let mounted = row_count(&f.rt, "browse-row-");
    let loaded = f.rt.state.browse.rows.len();
    println!("10k browse open: mounted {mounted}, loaded {loaded}");
    assert!(mounted < 120, "mounted card rows: {mounted}");
    assert!(loaded < 120, "loaded card rows: {loaded}");
    Ok(())
}

#[test]
fn removing_a_browse_card_deletes_media_no_note_names_any_more()
-> Result<(), String> {
    let mut f = fields_seed(&[("<img src=\"pic.png\">", "back")])?;
    let media = f.dir.path().join("collection.media");
    fs::create_dir_all(&media).map_err(|error| error.to_string())?;
    fs::write(media.join("pic.png"), b"pixels")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id = f.cards[0];
    let directory = media.clone();
    f.rt.update(move |state, tx| {
        state.options.paths.media_dir = directory;
        browse::remove_cards(state, &[id], tx);
    });
    f.rt.frame(STEP);
    assert!(
        !media.join("pic.png").exists(),
        "the image goes with the card"
    );

    f.rt.update(|state, tx| dispatch(state, &UiAction::Undo, tx));
    f.rt.frame(STEP);
    assert_eq!(
        fs::read(media.join("pic.png")).map_err(|error| error.to_string())?,
        b"pixels",
        "undo puts the image back"
    );
    {
        let mut f = seed(2, no_save())?;
        f.rt.update(|state, tx| state.goto(View::Browse, tx));
        f.rt.frame(STEP);
        expand_browse_decks(&mut f.rt)?;
        let id =
            f.rt.state
                .browse
                .hits
                .first()
                .map(|hit| hit.card_id)
                .ok_or("no card row")?;
        let note = f.rt.state.store.card(id).unwrap().unwrap();
        let tags = f.rt.state.store.note(note.note_id).unwrap().unwrap().tags;
        click_key(&mut f.rt, &format!("browse-row-{id}"))?;
        click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
        click_key(&mut f.rt, "browse-remove")?;
        f.rt.update(|state, tx| dispatch(state, &UiAction::Confirm, tx));
        f.rt.frame(STEP);
        assert!(
            f.rt.state.store.card(id).unwrap().is_none(),
            "the card is deleted before the undo"
        );
        press(&mut f.rt, Key::Command('z'), Mods::default());
        let restored =
            f.rt.state
                .store
                .card(id)
                .unwrap()
                .ok_or("the deleted card does not come back")?;
        assert_eq!(restored.note_id, note.note_id, "the note keeps its id");
        assert_eq!(restored.due, note.due, "the scheduling comes back");
        assert_eq!(
            f.rt.state.store.note(note.note_id).unwrap().unwrap().tags,
            tags,
            "the tags come back"
        );
        assert!(
            f.rt.state.browse.hits.iter().any(|hit| hit.card_id == id),
            "the table rows the card again"
        );
    }
    Ok(())
}

#[test]
fn browse_card_menu_deletes_the_selection_after_a_confirmation()
-> Result<(), String> {
    let mut f = seed(3, no_save())?;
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

    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{}", ids[2]),
        Mods {
            shift: true,
            ..Mods::default()
        },
    )?;
    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-remove")?;
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveCards { ref ids, .. }) if ids.len() == 3
        ),
        "the menu asks before deleting the selection"
    );
    f.rt.update(|state, tx| dispatch(state, &UiAction::Confirm, tx));
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.store.browse_cards("").unwrap().len(),
        0,
        "every selected card is gone"
    );
    assert_eq!(ids.len(), 3);
    Ok(())
}

#[test]
fn removing_a_deck_clears_a_browse_undo_that_restores_into_it()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id =
        f.rt.state
            .browse
            .hits
            .first()
            .map(|hit| hit.card_id)
            .ok_or("no card row")?;
    click_key(&mut f.rt, &format!("browse-row-{id}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-remove")?;
    f.rt.update(|state, tx| dispatch(state, &UiAction::Confirm, tx));
    f.rt.frame(STEP);
    assert!(
        f.rt.state.store.card(id).unwrap().is_none(),
        "the card is deleted before the undo"
    );
    let deck_id = f.deck;
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, &format!("decks-menu-{deck_id}-trigger"))?;
    click_label(&mut f.rt, "Remove")?;
    click_key(&mut f.rt, "confirm-primary")?;
    f.rt.frame(STEP);

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Command('z'), Mods::default());
    assert!(
        f.rt.state.store.card(id).unwrap().is_none(),
        "undo must not restore cards into a deleted deck"
    );
    Ok(())
}

fn note_type_choice(
    rt: &Rt,
    kind: StockModelKind,
) -> Result<(usize, ranki_model::Id), String> {
    rt.state
        .models
        .iter()
        .filter(|model| !model.is_image_occlusion())
        .enumerate()
        .find(|(_, model)| StockModelKind::of(model) == Some(kind))
        .map(|(index, model)| (index, model.id))
        .ok_or_else(|| format!("{} is missing from the picker", kind.name()))
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "changing every selected note plus the no-cards skip read as one note-type scenario"
)]
fn browse_changes_the_note_type_of_every_selected_note() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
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
    let notes =
        f.rt.state
            .store
            .cards_with_notes(&ids)
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|(_, note)| note.id)
            .collect::<Vec<_>>();
    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{}", ids[1]),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    let (choice, reversed) =
        note_type_choice(&f.rt, StockModelKind::BasicAndReversed)?;

    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-note-type")?;
    click_key(&mut f.rt, "browse-note-type-change")?;
    assert!(
        f.rt.find("browse-note-type-prompt-dialog").is_some(),
        "Change waits for a chosen type instead of closing"
    );
    click_key(&mut f.rt, "browse-note-type-select-trigger")?;
    click_key(&mut f.rt, &format!("option{choice}"))?;
    let trigger = by_key(&f.rt, "browse-note-type-select-trigger");
    text_in(&f.rt, "Basic (and reversed card)", &trigger);
    click_key(&mut f.rt, "browse-note-type-change")?;

    for note_id in &notes {
        let note = f.rt.state.store.note(*note_id).unwrap().unwrap();
        assert_eq!(note.model_id, reversed, "the note took the new type");
    }
    assert_eq!(
        f.rt.state.browse.hits.len(),
        4,
        "the reversed type adds a card per note and the table reloads"
    );
    assert!(f.rt.state.toasts.entries().iter().any(|toast| {
        toast.options.kind == ToastKind::Success
            && toast.options.text
                == "2 notes changed to Basic (and reversed card)"
    }));
    assert!(
        f.rt.find("browse-note-type-prompt").is_none(),
        "the prompt closes after the change"
    );
    {
        let mut f = seed(1, no_save())?;
        f.rt.update(|state, tx| state.goto(View::Browse, tx));
        f.rt.frame(STEP);
        expand_browse_decks(&mut f.rt)?;
        let card = f.rt.state.browse.hits[0].card_id;
        let note_id = f.rt.state.store.card(card).unwrap().unwrap().note_id;
        let model_id =
            f.rt.state.store.note(note_id).unwrap().unwrap().model_id;
        click_key(&mut f.rt, &format!("browse-row-{card}"))?;
        let (choice, _) = note_type_choice(&f.rt, StockModelKind::Cloze)?;
        click_key(&mut f.rt, &format!("browse-menu-{card}"))?;
        click_key(&mut f.rt, "browse-note-type")?;
        click_key(&mut f.rt, "browse-note-type-select-trigger")?;
        click_key(&mut f.rt, &format!("option{choice}"))?;
        click_key(&mut f.rt, "browse-note-type-change")?;
        let note = f.rt.state.store.note(note_id).unwrap().unwrap();
        assert_eq!(
            note.model_id, model_id,
            "a note with no cloze marker keeps its type and its card"
        );
        assert_eq!(f.rt.state.browse.hits.len(), 1);
        assert!(f.rt.state.toasts.entries().iter().any(|toast| {
            toast.options.kind == ToastKind::Warning
                && toast.options.text
                    == "Nothing changed: 1 note would make no cards"
        }));
    }
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "bury and suspend contrary actions share the mixed-selection scenario"
)]
fn browse_card_menu_on_a_due_card_in_a_mixed_selection_offers_bury()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    let (buried, due) = (f.cards[0], f.cards[1]);
    f.rt.state
        .store
        .bury_cards(&[buried])
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    click_key(&mut f.rt, &format!("browse-row-{buried}"))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{due}"),
        Mods {
            shift: true,
            ..Mods::default()
        },
    )?;

    click_key(&mut f.rt, &format!("browse-menu-{due}"))?;
    assert!(
        f.rt.find("browse-bury").is_some(),
        "a due card in a mixed selection offers Bury"
    );
    assert!(
        f.rt.find("browse-unbury").is_none(),
        "a due card in a mixed selection does not also offer Unbury"
    );
    click_key(&mut f.rt, "browse-bury")?;
    f.rt.frame(STEP);

    let queue_of = |id| {
        f.rt.state
            .store
            .card(id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| String::from("no seeded card"))
            .map(|card| card.queue)
    };
    assert_eq!(queue_of(due)?, ranki_model::CardQueue::ManuallyBuried);
    assert_eq!(queue_of(buried)?, ranki_model::CardQueue::ManuallyBuried);

    click_key(&mut f.rt, &format!("browse-menu-{due}"))?;
    assert!(
        f.rt.find("browse-unbury").is_some(),
        "the buried card offers Unbury once the write lands"
    );
    {
        let mut f = seed(2, no_save())?;
        let (first, id) = (f.cards[0], f.cards[1]);
        let card =
            f.rt.state
                .store
                .card(id)
                .map_err(|error| error.to_string())?
                .ok_or("no seeded card")?;
        f.rt.state
            .store
            .suspend_card(&card)
            .map_err(|error| error.to_string())?;
        f.rt.update(|state, tx| state.goto(View::Browse, tx));
        f.rt.frame(STEP);
        expand_browse_decks(&mut f.rt)?;
        click_key(&mut f.rt, &format!("browse-row-{first}"))?;
        click_key_with(
            &mut f.rt,
            &format!("browse-row-{id}"),
            Mods {
                shift: true,
                ..Mods::default()
            },
        )?;
        for opened in [first, id] {
            click_key(&mut f.rt, &format!("browse-menu-{opened}"))?;
            assert!(
                f.rt.find("browse-suspend").is_some(),
                "a mixed selection offers Suspend"
            );
            assert!(
                f.rt.find("browse-unsuspend").is_none(),
                "a mixed selection does not also offer Unsuspend"
            );
            f.rt.update(|state, _| state.browse.close_menu());
            f.rt.frame(STEP);
        }
        click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
        click_key(&mut f.rt, "browse-suspend")?;
        f.rt.frame(STEP);
        click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
        assert!(
            f.rt.find("browse-unsuspend").is_some(),
            "an all-suspended selection offers Unsuspend"
        );
        assert!(
            f.rt.find("browse-suspend").is_none(),
            "an all-suspended selection does not also offer Suspend"
        );
    }
    Ok(())
}

#[test]
fn browse_edit_tags_opens_with_existing_tags_and_saves_the_edited_list()
-> Result<(), String> {
    let mut f = seed(3, no_save())?;
    let (first, second, third) = (f.cards[0], f.cards[1], f.cards[2]);
    let mut notes = Vec::new();
    for id in [first, second, third] {
        notes.push(
            f.rt.state
                .store
                .card(id)
                .map_err(|error| error.to_string())?
                .ok_or("no seeded card")?
                .note_id,
        );
    }
    let (note_id, other_id, plain_id) = (notes[0], notes[1], notes[2]);
    for (note, tags) in [
        (note_id, vec![String::from("old"), String::from("keep")]),
        (other_id, vec![String::from("solo")]),
    ] {
        f.rt.state
            .store
            .edit_note_tags(&[note], &ranki_model::TagEdit::adding(&tags))
            .map_err(|error| error.to_string())?;
    }
    f.rt.state
        .store
        .bury_cards(&[third])
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    click_key(&mut f.rt, &format!("browse-row-{first}"))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{third}"),
        Mods {
            shift: true,
            ..Mods::default()
        },
    )?;

    click_key(&mut f.rt, &format!("browse-menu-{first}"))?;
    assert!(
        f.rt.find("browse-add-tags").is_none()
            && f.rt.find("browse-remove-tags").is_none(),
        "the menu has one tag action"
    );
    click_key(&mut f.rt, "browse-edit-tags")?;

    let prompt = by_key(&f.rt, "browse-tag-prompt-dialog");
    text_in(&f.rt, "old", &prompt);
    text_in(&f.rt, "keep", &prompt);
    text_in(&f.rt, "solo", &prompt);

    click_label(&mut f.rt, "Remove solo")?;
    click_label(&mut f.rt, "Remove old")?;
    click_key(&mut f.rt, "browse-tags-input")?;
    text(&mut f.rt, "fresh ");
    click_key(&mut f.rt, "browse-tags-save")?;
    f.rt.frame(STEP);

    let tags_of = |note_id| {
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| String::from("the note is gone"))
            .map(|note| note.tags)
    };
    assert_eq!(tags_of(note_id)?, ["fresh", "keep"]);
    assert_eq!(
        tags_of(other_id)?,
        ["fresh"],
        "dropping a chip removes it only where a note carries it"
    );
    assert_eq!(
        tags_of(plain_id)?,
        ["fresh"],
        "a typed tag reaches a note that carried none"
    );
    Ok(())
}

#[test]
fn ctrl_a_selects_every_matching_card() -> Result<(), String> {
    let mut f = fields_seed(&[
        ("Apple one?", "a"),
        ("Banana?", "b"),
        ("Apple two?", "c"),
    ])?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let all =
        f.rt.state
            .browse
            .hits
            .iter()
            .map(|hit| hit.card_id)
            .collect::<Vec<_>>();
    press(
        &mut f.rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        f.rt.state.browse.selection.items(),
        all.as_slice(),
        "Ctrl+A selects every card"
    );

    click_key(&mut f.rt, "browse-search")?;
    text(&mut f.rt, "Apple");
    assert_eq!(settle_hits(&mut f.rt, "Apple"), 2);
    press(&mut f.rt, Key::Escape, Mods::default());
    let matched =
        f.rt.state
            .browse
            .hits
            .iter()
            .map(|hit| hit.card_id)
            .collect::<Vec<_>>();
    press(
        &mut f.rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        f.rt.state.browse.selection.items(),
        matched.as_slice(),
        "Ctrl+A selects only the matches"
    );
    assert!(
        !f.rt.state.browse.selection.contains(&f.cards[1]),
        "the filtered-out card stays unselected"
    );
    Ok(())
}
