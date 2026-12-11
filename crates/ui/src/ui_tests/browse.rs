//! Browse screen: search, the deck tree, virtualized rows and the
//! asynchronous row cache.

use super::{
    Rt, STEP, by_key, click_center, click_key, click_key_with, click_label,
    expand_browse_decks, fields_seed, no_save, placed, press, row_count, seed,
    text, text_in,
};
use crate::{
    app::{Confirmation, ToastKind, UiAction, View, dispatch},
    browse::{self, QueryResult},
};
use ranki_model::StockModelKind;
use rune::{Key, Mods};
use std::fs;
use std::time::Instant;

#[test]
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
    Ok(())
}

#[test]
fn clicking_the_search_icon_or_keycap_focuses_the_field() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert!(
        !by_key(&f.rt, "browse-search-input").focused,
        "the field starts unfocused"
    );

    // The icon sits 12 points of padding and half its 18 point glyph in from
    // the bar's left edge.
    let bar = by_key(&f.rt, "browse-search");
    click_center(&mut f.rt, [bar.rect[0], bar.rect[1], 42.0, bar.rect[3]]);
    assert!(
        by_key(&f.rt, "browse-search-input").focused,
        "clicking the icon focuses the field"
    );
    text(&mut f.rt, "a");
    assert_eq!(f.rt.state.browse.search.text, "a");

    f.rt.update(|_, tx| tx.blur());
    f.rt.frame(STEP);
    assert!(
        !by_key(&f.rt, "browse-search-input").focused,
        "blur leaves the field unfocused"
    );

    let bar = by_key(&f.rt, "browse-search");
    let cap = text_in(&f.rt, "/", &bar);
    click_center(&mut f.rt, cap.rect);
    assert!(
        by_key(&f.rt, "browse-search-input").focused,
        "clicking the / keycap focuses the field"
    );
    Ok(())
}

#[test]
fn browse_search_matches_tags_decks_and_note_types() -> Result<(), String> {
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
        .edit_note_tags(&[note], &[String::from("vermouth")], &[])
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
    Ok(())
}

/// Runs the search debounce and the worker read until the table shows the
/// results of `text`, and returns how many rows match.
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

    f.rt.update(|state, tx| dispatch(state, UiAction::Undo, tx));
    f.rt.frame(STEP);
    assert_eq!(
        fs::read(media.join("pic.png")).map_err(|error| error.to_string())?,
        b"pixels",
        "undo puts the image back"
    );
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
    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.store.browse_cards("").unwrap().len(),
        0,
        "every selected card is gone"
    );
    assert_eq!(ids.len(), 3);
    Ok(())
}

/// The primary-modifier Z the window sends for Ctrl Z off macOS.
fn ctrl_z(rt: &mut Rt) {
    press(rt, Key::Command('z'), Mods::default());
}

#[test]
fn browse_ctrl_z_puts_a_deleted_card_and_note_back() -> Result<(), String> {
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
    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    f.rt.frame(STEP);
    assert!(
        f.rt.state.store.card(id).unwrap().is_none(),
        "the card is deleted before the undo"
    );

    ctrl_z(&mut f.rt);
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
    Ok(())
}

/// The picker's position of a stock type, which is the option key the listbox
/// draws it under.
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
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Success
            && toast.text == "2 notes changed to Basic (and reversed card)"
    }));
    assert!(
        f.rt.find("browse-note-type-prompt").is_none(),
        "the prompt closes after the change"
    );
    Ok(())
}

#[test]
fn browse_note_type_change_skips_a_note_the_type_would_leave_without_cards()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let card = f.rt.state.browse.hits[0].card_id;
    let note_id = f.rt.state.store.card(card).unwrap().unwrap().note_id;
    let model_id = f.rt.state.store.note(note_id).unwrap().unwrap().model_id;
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
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Warning
            && toast.text == "Nothing changed: 1 note would make no cards"
    }));
    Ok(())
}

#[test]
fn browse_manage_button_opens_the_card_menu_on_press_down() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id = f.rt.state.browse.hits[0].card_id;
    let (x, y) =
        f.rt.find(&format!("browse-menu-{id}"))
            .ok_or("no menu button")?;
    f.rt.pointer_down(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-remove").is_some(),
        "the manage button opens the menu on press down, like a right click"
    );
    f.rt.pointer_up(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-remove").is_some(),
        "the release leaves it open"
    );
    Ok(())
}

#[test]
fn browse_card_menu_shows_only_the_bury_contrary_action() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    let (first, id) = (f.cards[0], f.cards[1]);
    f.rt.state
        .store
        .bury_cards(&[id])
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

    // The selection is mixed, so it offers Bury whichever card the menu
    // opened on. Burying sets the due card buried and leaves the buried
    // one buried.
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    assert!(
        f.rt.find("browse-bury").is_some(),
        "a mixed selection offers Bury"
    );
    assert!(
        f.rt.find("browse-unbury").is_none(),
        "a mixed selection does not also offer Unbury"
    );

    click_key(&mut f.rt, "browse-bury")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    assert!(
        f.rt.find("browse-unbury").is_some(),
        "an all-buried selection offers Unbury"
    );
    assert!(
        f.rt.find("browse-bury").is_none(),
        "an all-buried selection does not also offer Bury"
    );
    Ok(())
}

#[test]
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

    // The menu opens on the due card, but the selection rule decides: a
    // mixed selection offers Bury, and burying leaves the already buried
    // card buried.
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
    Ok(())
}

#[test]
fn browse_card_menu_shows_only_the_suspend_contrary_action()
-> Result<(), String> {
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

    // Mixed selections offer Suspend whichever card opened the menu.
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
            .edit_note_tags(&[note], &tags, &[])
            .map_err(|error| error.to_string())?;
    }
    // The third selected note carries no tags and its card is buried. Tag
    // edits still reach it, and buried cards tag like any other note.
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
fn opening_and_closing_a_browse_deck_both_animate_their_rows()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    f.rt.frame(1.0);
    assert_eq!(row_count(&f.rt, "browse-row-"), 2, "deck starts open");

    click_key(&mut f.rt, "browse-group-Seeded")?;
    let closing =
        f.rt.elements()
            .iter()
            .filter(|element| {
                element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("browse-row-"))
            })
            .count();
    assert_eq!(closing, 2, "closing folds both cards out");
    f.rt.frame(1.0);
    assert_eq!(row_count(&f.rt, "browse-row-"), 0, "deck closed");

    click_key(&mut f.rt, "browse-group-Seeded")?;
    let rows: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("browse-row-"))
            })
            .collect();
    assert_eq!(rows.len(), 2, "opening shows both cards");
    assert!(
        rows.iter()
            .any(|row| row.moving || row.opacity < 0.999 || !placed(row)),
        "opening a deck must animate like closing does"
    );
    let travelling = rows
        .iter()
        .max_by(|a, b| a.target[1].total_cmp(&b.target[1]))
        .ok_or("opening rows missing")?;
    assert!(
        travelling.rect[1] < travelling.target[1] - 0.5,
        "opening rows travel out of their header"
    );
    let landed_key = travelling.key.clone();

    f.rt.frame(1.0);
    let landed = by_key(&f.rt, landed_key.as_deref().unwrap_or_default());
    assert!(
        landed.opacity > 0.999 && placed(&landed),
        "opened rows land"
    );
    Ok(())
}

#[test]
fn right_clicking_a_browse_deck_row_opens_the_decks_menu() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);

    let row = by_key(&f.rt, "browse-group-Seeded");
    let x = row.rect[0] + row.rect[2] * 0.5;
    let y = row.rect[1] + row.rect[3] * 0.5;
    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(0.05);
    assert!(
        f.rt.state.decks_ui.menu.is_some(),
        "a right click on the deck row opens the deck menu"
    );
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.label.as_deref() == Some("Rename")),
        "the menu the decks screen draws is the one on screen"
    );

    click_label(&mut f.rt, "Remove")?;
    let removed = matches!(
        &f.rt.state.confirmation,
        Some(Confirmation::RemoveDeck { id, .. }) if *id == f.deck
    );
    assert!(removed, "Remove asks before deleting the deck");
    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    f.rt.frame(STEP);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(
        decks.iter().all(|deck| deck.id != f.deck),
        "confirming removes the deck from browse"
    );
    Ok(())
}

#[test]
fn browse_deck_menu_renames_the_deck_from_the_browse_screen()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;

    click_key(&mut f.rt, &format!("browse-deck-menu-{}-trigger", f.deck))?;
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.label.as_deref() == Some("Rename")),
        "the three-dot button opens the deck menu"
    );
    click_label(&mut f.rt, "Rename")?;
    assert_eq!(f.rt.state.decks_ui.rename, Some(f.deck));
    assert!(
        f.rt.find("decks-rename-submit").is_some(),
        "the rename dialog draws on the browse screen"
    );

    click_label(&mut f.rt, "Deck name")?;
    for _ in 0..f.rt.state.decks_ui.rename_edit.text.len() {
        press(&mut f.rt, Key::Backspace, Mods::default());
    }
    text(&mut f.rt, "Renamed");
    click_key(&mut f.rt, "decks-rename-submit")?;
    f.rt.frame(STEP);

    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(
        decks.iter().any(|deck| deck.name == "Renamed"),
        "the rename landed in the collection"
    );
    assert!(
        f.rt.state.browse.expanded.contains("Renamed"),
        "the renamed deck stays open in the browse table"
    );
    // The reload re-queries, so the drawn entries follow once it lands.
    for _ in 0..40 {
        let settled = f.rt.state.browse.hits.len() == 2
            && f.rt
                .state
                .browse
                .hits
                .iter()
                .all(|hit| hit.deck_path == "Renamed");
        if settled {
            break;
        }
        let now = f.rt.state.clock + 0.05;
        f.rt.update(|state, tx| {
            browse::tick(state, now, tx);
        });
        f.rt.frame(0.05);
    }
    assert!(
        f.rt.find("browse-group-Renamed").is_some(),
        "the renamed deck draws in the table"
    );
    assert_eq!(
        row_count(&f.rt, "browse-row-"),
        2,
        "the renamed deck draws open with its cards"
    );
    assert!(
        f.rt.state
            .browse
            .hits
            .iter()
            .all(|hit| hit.deck_path == "Renamed"),
        "the hits carry the new deck path"
    );
    Ok(())
}
