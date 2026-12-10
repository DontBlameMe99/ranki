//! Browse screen: search, the deck tree, virtualized rows and the
//! asynchronous row cache.

use super::{
    EPS, Fixture, Rt, STEP, assert_close, assert_near, by_key, click_key,
    click_key_with, contains, counting_seed, descendants, double_click_key,
    expand_browse_decks, fields_seed, no_save, press, row_count, runtime_at,
    seed, start_review, text, text_in,
};
use crate::{
    app::{self, Confirmation, SetAside, ToastKind, UiAction, View, dispatch},
    browse::{self, QueryResult},
};
use ranki_model::{CardQueue, NewNote, StockModelKind};
use rune::{Color, Key, Mods, accesskit::Toggled};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

fn scroll_browse_to(rt: &mut Rt, row: usize) {
    let row_f = f32::from(u16::try_from(row).unwrap_or(u16::MAX));
    let y = row_f * 60.0 + 80.0;
    rt.update(|_, tx| tx.scroll_to_y("browse-table", y));
    rt.frame(STEP);
}

fn assert_color(actual: Color, expected: &str, label: &str) {
    assert_eq!(
        actual.hex(),
        format!("{expected}ff"),
        "{label} has the wrong color"
    );
}

#[test]
fn browse_card_menus_open_from_the_row_and_actions_button() -> Result<(), String>
{
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no selected card")?;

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
            Some(Confirmation::RemoveCards { ref ids, .. })
                if ids.as_slice() == [id]
        ),
        "the right-click menu acts on the card"
    );
    Ok(())
}

#[test]
fn browse_card_menu_opens_while_the_right_button_is_still_down()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no selected card")?;
    let (x, y) =
        f.rt.find(&format!("browse-question-{id}"))
            .ok_or("no card question")?;

    f.rt.secondary_down(x, y);
    f.rt.frame(STEP);
    let menu = by_key(&f.rt, "browse-edit");
    assert!(
        menu.opacity > 0.9,
        "the press shows the menu whole, not fading in at {}",
        menu.opacity
    );

    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-edit").is_some(),
        "the release leaves the menu open"
    );
    Ok(())
}

#[test]
fn a_press_on_the_page_header_opens_no_card_menu() -> Result<(), String> {
    let mut f = seed(40, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    scroll_browse_to(&mut f.rt, 20);
    assert!(
        row_count(&f.rt, "browse-row-") > 0,
        "the table still shows rows"
    );

    let search = by_key(&f.rt, "browse-search");
    let table = by_key(&f.rt, "browse-table");
    assert!(
        search.rect[1] < table.rect[1],
        "the search field is above the table"
    );
    let x = table.rect[0] + table.rect[2] - 12.0;
    let y = search.rect[1] + 12.0;
    let covers = f.rt.elements().iter().any(|element| {
        let [left, top, width, height] = element.rect;
        !element.exiting
            && element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("browse-row-"))
            && x >= left
            && x <= left + width
            && y >= top
            && y <= top + height
    });
    assert!(
        covers,
        "a scrolled-out row's box covers the header, where the press goes"
    );
    f.rt.secondary_down(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-edit").is_none(),
        "a press above the table opens no card menu"
    );
    Ok(())
}

#[test]
fn a_toast_over_the_page_does_not_swallow_the_right_click() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no selected card")?;
    f.rt.update(|state, _tx| state.toast(ToastKind::Success, "Saved"));
    f.rt.frame(STEP);
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.key.as_deref() == Some("toast-stack")),
        "the toast is up over the page"
    );

    let (x, y) =
        f.rt.find(&format!("browse-question-{id}"))
            .ok_or("no card question")?;
    f.rt.secondary_down(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-edit").is_some(),
        "the press still opens the menu under the toast"
    );
    Ok(())
}

#[test]
fn double_clicking_a_card_row_opens_it_for_editing() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no selected card")?;
    let note_id =
        f.rt.state
            .store
            .card(id)
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?
            .note_id;
    let front =
        f.rt.state
            .store
            .note(note_id)
            .map_err(|error| error.to_string())?
            .and_then(|note| note.fields.first().cloned())
            .ok_or("no note field")?;

    double_click_key(&mut f.rt, &format!("browse-row-{id}"))?;
    f.rt.frame(STEP);

    assert_eq!(
        f.rt.state.view,
        View::AddCard,
        "a double click opens the card in the edit form"
    );
    assert_eq!(
        f.rt.state
            .add
            .fields
            .first()
            .map(|field| field.text.clone()),
        Some(front),
        "the form loads the note behind the card"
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
fn browse_opens_the_selected_card_deck_and_toggles_it_on_click()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert!(
        f.rt.state.browse.expanded.contains("Seeded"),
        "the selected card's deck starts open"
    );
    assert_eq!(
        row_count(&f.rt, "browse-row-"),
        2,
        "the selected card's rows show"
    );

    click_key(&mut f.rt, "browse-group-Seeded")?;
    assert!(!f.rt.state.browse.expanded.contains("Seeded"));
    assert_eq!(row_count(&f.rt, "browse-row-"), 0);

    click_key(&mut f.rt, "browse-group-Seeded")?;
    assert!(f.rt.state.browse.expanded.contains("Seeded"));
    assert_eq!(row_count(&f.rt, "browse-row-"), 2);
    Ok(())
}

#[test]
fn browse_keeps_a_closed_deck_closed_while_the_query_repeats()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "browse-group-Seeded")?;
    assert!(!f.rt.state.browse.expanded.contains("Seeded"));

    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    assert!(
        !f.rt.state.browse.expanded.contains("Seeded"),
        "a closed deck stays closed when the same query runs again"
    );
    assert_eq!(row_count(&f.rt, "browse-row-"), 0);
    Ok(())
}

#[test]
fn browse_opens_the_decks_above_the_selected_card() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    let leaf =
        f.rt.state
            .store
            .create_deck("Seeded::Child::Leaf")
            .map_err(|error| error.to_string())?;
    let note = NewNote {
        model_id: model.id,
        deck_id: leaf.id,
        fields: vec![String::from("Deep card?"), String::from("Answer")],
        tags: Vec::new(),
    };
    let _ =
        f.rt.state
            .store
            .add_note(&note)
            .map_err(|error| error.to_string())?;
    f.rt.update(|state, tx| {
        state.reload_collection();
        state.goto(View::Browse, tx);
    });
    f.rt.frame(STEP);
    for path in ["Seeded", "Seeded::Child", "Seeded::Child::Leaf"] {
        assert!(
            f.rt.state.browse.expanded.contains(path),
            "{path} should be open above the selected card"
        );
        assert!(f.rt.find(&format!("browse-group-{path}")).is_some());
    }
    assert_eq!(row_count(&f.rt, "browse-row-"), 1);
    Ok(())
}

#[test]
fn browse_preview_is_empty_without_a_selection() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    let card =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no selected card")?;
    assert!(f.rt.find("browse-preview-title").is_some());

    click_key_with(
        &mut f.rt,
        &format!("browse-row-{card}"),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    assert_eq!(
        f.rt.state.browse.selection.primary().copied(),
        None,
        "Ctrl-click clears the selection"
    );
    assert!(f.rt.find("browse-detail").is_some(), "the panel stays");
    assert!(
        f.rt.find("browse-preview-title").is_none(),
        "an unselected panel draws no card"
    );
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
    assert_eq!(
        f.rt.state.browse.selection.primary().copied(),
        Some(card_id)
    );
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
    assert!(!f.rt.state.browse.expanded.is_empty());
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
    assert_eq!(f.rt.state.browse.selection.items().len(), 0);
    assert_eq!(f.rt.state.browse.query.as_deref(), Some("Question 1"));
    assert!(!f.rt.state.browse.loading);
    // The failed pair stays cached, so the next tick does not redispatch.
    let dispatches = f.rt.state.browse.dispatches;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(f.rt.state.browse.dispatches, dispatches);
    Ok(())
}

#[test]
fn browse_no_match_panel_holds_until_the_unfiltered_cards_return()
-> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| {
        state.browse.search = rune::TextEdit::new("Question 9");
    });
    let generation = f.rt.state.browse.generation;
    let modified = f.rt.state.collection_modified;
    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation,
            query: String::from("Question 9"),
            modified,
            result: Ok(Vec::new()),
        },
    );
    let now = f.rt.state.clock;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    f.rt.frame(STEP);
    assert!(f.rt.state.browse.hits.is_empty());
    let panel = by_key(&f.rt, "browse-empty");
    text_in(&f.rt, "No cards match", &panel);
    assert!(
        descendants(&f.rt, "browse-empty")
            .iter()
            .all(|element| element.text.as_deref()
                != Some("Try a different search")),
        "the panel drops the subtext"
    );

    click_key(&mut f.rt, "browse-empty-clear")?;
    assert_eq!(f.rt.state.browse.search.text, "");
    assert!(
        f.rt.find("browse-empty-add").is_none(),
        "a cleared search does not claim the collection is empty"
    );
    text_in(&f.rt, "No cards match", &by_key(&f.rt, "browse-empty"));

    let generation = f.rt.state.browse.generation;
    let matches =
        f.rt.state
            .store
            .browse_cards("")
            .map_err(|error| error.to_string())?;
    browse::queue_result(
        &f.rt.state,
        QueryResult {
            generation,
            query: String::new(),
            modified,
            result: Ok(matches),
        },
    );
    let now = f.rt.state.clock;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.browse.hits.len(), 3);
    assert!(
        f.rt.find("browse-empty").is_none(),
        "the cards replace the panel"
    );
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
    // The dispatch runs outside a frame: a frame polls the worker's read as
    // soon as it lands, which clears the in-flight state before the test can
    // hold the slot.
    let now = f.rt.state.clock;
    f.rt.update(|state, tx| {
        browse::tick(state, now, tx);
    });
    assert_eq!(f.rt.state.browse.dispatches, 1);

    browse::wait_for_query(&f.rt.state);
    // A later-generation result is never replaced by an older one, so the
    // worker's read is dropped instead of committed.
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
    // A tick outside a frame arms its wake on the next one, so what shows the
    // query still asking is the deadline following the clock rather than the
    // dispatch it started from.
    let next = f.rt.wake_deadline().expect("in-flight query keeps waking");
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
    let due = by_key(&f.rt, &format!("browse-due-{card_id}"));
    let laid_out = element.text_size.ok_or("the row text has no drawn size")?;
    let slot = due.rect[0] - element.rect[0];
    assert!(
        laid_out[0] <= slot + EPS,
        "an unbroken word is drawn {} pt wide in a {slot} pt row",
        laid_out[0]
    );
    let preview = by_key(&f.rt, "browse-preview-front");
    assert!(preview.wrap, "long preview text wraps");
    Ok(())
}

#[test]
fn browse_marks_leech_cards_in_the_row() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![
                    String::from("Capital of Spain?"),
                    String::from("Madrid"),
                ],
                tags: vec![String::from("spanish"), String::from("leech")],
            })
            .map_err(|error| error.to_string())?;
    let leech_card = *cards.first().ok_or("new note has no card")?;
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![
                    String::from("Capital of France?"),
                    String::from("Paris"),
                ],
                tags: vec![String::from("spanish")],
            })
            .map_err(|error| error.to_string())?;
    let plain_card = *cards.first().ok_or("new note has no card")?;
    f.rt.state.reload_collection();

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;

    let row = by_key(&f.rt, &format!("browse-row-{leech_card}"));
    let chip = by_key(&f.rt, &format!("browse-leech-{leech_card}"));
    assert!(
        contains(row.rect, chip.rect) && chip.rect[2] > 0.0,
        "the leech chip is drawn inside the card's row"
    );
    let ink = text_in(&f.rt, "leech", &chip);
    assert_color(
        ink.text_color.ok_or("the chip label has no color")?,
        "#fab387",
        "leech chip label",
    );
    let due = by_key(&f.rt, &format!("browse-due-{leech_card}"));
    assert!(
        chip.rect[0] + chip.rect[2] <= due.rect[0] + EPS,
        "the leech chip runs into the DUE column"
    );
    assert!(
        f.rt.find(&format!("browse-leech-{plain_card}")).is_none(),
        "a card without the tag shows no chip"
    );
    let question = by_key(&f.rt, &format!("browse-question-{leech_card}"));
    assert_eq!(
        question.text.as_deref(),
        Some("Capital of Spain?"),
        "the leech chip leaves the question alone"
    );
    assert_eq!(
        row.label.as_deref(),
        Some("Select card Capital of Spain?, leech"),
        "a screen reader hears the leech mark on the row"
    );
    let plain_row = by_key(&f.rt, &format!("browse-row-{plain_card}"));
    assert_eq!(
        plain_row.label.as_deref(),
        Some("Select card Capital of France?"),
        "a plain card carries no leech mark"
    );
    Ok(())
}

#[test]
fn browse_names_and_draws_image_occlusion_cards() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::ImageOcclusion)
            .map_err(|error| error.to_string())?
            .id;
    let cards =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id,
                deck_id: f.deck,
                fields: vec![
                    String::from(
                        "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.3:height=0.2}}",
                    ),
                    String::from(r#"<img src="cat.png">"#),
                    String::new(),
                    String::new(),
                    String::new(),
                ],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    let card_id = *cards.first().ok_or("new note has no card")?;
    f.rt.state.reload_collection();

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    f.rt.update(|state, _| state.browse.selection.select(card_id));
    f.rt.frame(STEP);

    let row = by_key(&f.rt, &format!("browse-question-{card_id}"));
    assert_eq!(
        row.text.as_deref(),
        Some("cat.png (Occlusion)"),
        "the row names the picture and marks the occlusion"
    );
    let due = by_key(&f.rt, &format!("browse-due-{card_id}"));
    assert!(
        row.rect[0] + row.rect[2] <= due.rect[0] + EPS,
        "row text runs into the DUE column: {} > {}",
        row.rect[0] + row.rect[2],
        due.rect[0]
    );
    for element in f.rt.elements() {
        if let Some(value) = element.text {
            assert!(
                !value.contains("image-occlusion:"),
                "browse still shows raw occlusion markers: {value}"
            );
        }
    }

    let panel = by_key(&f.rt, &format!("browse-detail-{card_id}"));
    let masks = by_key(&f.rt, "browse-preview-occlusion-0");
    let picture = by_key(&f.rt, "browse-preview-occlusion-1");
    for (label, rect) in [("masks", masks.rect), ("picture", picture.rect)] {
        assert!(rect[2] > 0.0 && rect[3] > 0.0, "{label} drew nothing");
        assert!(
            rect[0] + rect[2] <= panel.rect[0] + panel.rect[2] + EPS,
            "{label} runs past the preview panel"
        );
    }

    assert!(
        descendants(&f.rt, "browse-preview-occlusion-0")
            .iter()
            .any(|mask| { mask.fill.a > 0.5 && mask.fill.r > mask.fill.b }),
        "the occlusion field hides its mask behind a solid fill"
    );
    assert!(
        descendants(&f.rt, "browse-preview-occlusion-1")
            .iter()
            .any(|mask| {
                mask.border_color.is_some_and(|border| border.r > border.b)
                    && mask.fill.a < 0.5
            }),
        "the picture field outlines every mask"
    );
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
    f.rt.update(|state, _| state.browse.selection.select(card_id));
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

#[test]
fn browse_short_phone_wheel_over_table_scrolls_the_page() -> Result<(), String>
{
    let f = seed(2, no_save())?;
    let mut rt = runtime_at(f.rt.state, (320.0, 480.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;

    let selected = rt
        .state
        .browse
        .selection
        .primary()
        .copied()
        .ok_or("no selected card")?;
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

/// A deck three levels down sits one step in from its parent, and a deeper
/// step is the smaller one, so a chain of decks stays inside the name column.
#[test]
fn every_level_of_a_nested_deck_moves_in() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let deep =
        f.rt.state
            .store
            .create_deck("Deep::Two::Three")
            .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id,
            deck_id: deep.id,
            fields: vec![
                String::from("Deep question?"),
                String::from("Answer"),
            ],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, tx| {
        state.reload_collection();
        state.goto(View::Browse, tx);
    });
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;

    // The chevron of a group row is where the level's indent lands, and where
    // its rule sits.
    let chevron_x = |path: &str| -> Result<f32, String> {
        let collapse = format!("Collapse deck {path}");
        let expand = format!("Expand deck {path}");
        let chevron = f.rt.elements().into_iter().find(|element| {
            let label = element.label.as_deref();
            element.role == "button"
                && (label == Some(collapse.as_str())
                    || label == Some(expand.as_str()))
        });
        chevron
            .map(|element| element.rect[0])
            .ok_or_else(|| format!("no chevron for {path}"))
    };
    let first_level = chevron_x("Deep::Two")? - chevron_x("Deep")?;
    let second_level = chevron_x("Deep::Two::Three")? - chevron_x("Deep::Two")?;
    assert_near(
        first_level,
        44.0,
        "a subdeck starts one chevron column past its parent",
    );
    assert_near(
        second_level,
        16.0,
        "each level past the first takes the smaller step",
    );
    assert!(
        second_level < first_level,
        "a deeper level steps {second_level}, the first {first_level}"
    );
    Ok(())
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
    assert_eq!(f.rt.state.browse.selection.primary().copied(), Some(first));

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
    let moved =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no card selected")?;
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
fn browse_ctrl_click_selects_several_cards_and_removes_them()
-> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let cards =
        f.rt.state
            .browse
            .hits
            .iter()
            .map(|hit| hit.card_id)
            .collect::<Vec<_>>();

    click_key(&mut f.rt, &format!("browse-row-{}", cards[0]))?;
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    click_key_with(&mut f.rt, &format!("browse-row-{}", cards[2]), ctrl)?;
    assert_eq!(f.rt.state.browse.selection.items(), &[cards[0], cards[2]]);
    assert_eq!(
        f.rt.state.browse.selection.primary().copied(),
        Some(cards[2]),
        "the last click owns the preview"
    );

    let (x, y) =
        f.rt.find(&format!("browse-question-{}", cards[2]))
            .ok_or("no card question")?;
    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-edit").is_none(),
        "several cards cannot be edited at once"
    );
    click_key(&mut f.rt, "browse-remove")?;
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RemoveCards { ref ids, .. })
                if ids.as_slice() == [cards[0], cards[2]]
        ),
        "the menu removes every selected card"
    );

    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    f.rt.frame(STEP);
    let remaining =
        f.rt.state
            .store
            .browse_cards("")
            .map_err(|error| error.to_string())?;
    assert_eq!(
        remaining
            .iter()
            .map(|card| card.card_id)
            .collect::<Vec<_>>(),
        vec![cards[1]],
        "only the unselected card is left"
    );
    assert_eq!(f.rt.state.browse.hits.len(), 1);
    assert_eq!(
        f.rt.state.browse.selection.items(),
        &[cards[1]],
        "the reload selects the card that is left"
    );
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Success && toast.text == "Removed 2 cards"
    }));
    Ok(())
}

#[test]
fn browse_ctrl_click_toggles_a_card_out_of_the_selection() -> Result<(), String>
{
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
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };

    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    click_key_with(&mut f.rt, &format!("browse-row-{}", ids[1]), ctrl)?;
    assert_eq!(f.rt.state.browse.selection.items(), &[ids[0], ids[1]]);

    click_key_with(&mut f.rt, &format!("browse-row-{}", ids[1]), ctrl)?;
    assert_eq!(f.rt.state.browse.selection.items(), &[ids[0]]);
    assert_eq!(f.rt.state.browse.selection.primary().copied(), Some(ids[0]));
    Ok(())
}

#[test]
fn browse_shift_click_extends_the_selection_from_the_anchor()
-> Result<(), String> {
    let mut f = seed(4, no_save())?;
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
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };

    click_key(&mut f.rt, &format!("browse-row-{}", ids[1]))?;
    click_key_with(&mut f.rt, &format!("browse-row-{}", ids[3]), shift)?;
    assert_eq!(f.rt.state.browse.selection.items(), &ids[1..=3]);

    click_key_with(&mut f.rt, &format!("browse-row-{}", ids[0]), shift)?;
    assert_eq!(
        f.rt.state.browse.selection.items(),
        &ids[0..=1],
        "a second Shift-click re-measures from the same anchor"
    );
    assert_eq!(f.rt.state.browse.selection.primary().copied(), Some(ids[1]));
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
fn suspend_and_bury_keys_hit_the_focused_browse_card() -> Result<(), String> {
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
    let (first, second) = (ids[0], ids[1]);
    click_key(&mut f.rt, &format!("browse-row-{first}"))?;
    assert_eq!(f.rt.state.browse.selection.primary().copied(), Some(first));

    press(
        &mut f.rt,
        Key::Text("@".into()),
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let suspended =
        f.rt.state
            .store
            .card(first)
            .map_err(|error| error.to_string())?
            .ok_or("missing card")?;
    assert_eq!(suspended.queue, ranki_model::CardQueue::Suspended);
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| { toast.text == "1 card suspended" }),
        "the toast names the action"
    );

    press(&mut f.rt, Key::Text("-".into()), Mods::default());
    let still =
        f.rt.state
            .store
            .card(first)
            .map_err(|error| error.to_string())?
            .ok_or("missing card")?;
    assert_eq!(
        still.queue,
        ranki_model::CardQueue::Suspended,
        "burying a suspended card leaves the suspension alone"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| { toast.text == "Nothing to bury" }),
        "the toast says the bury parked nothing"
    );

    click_key(&mut f.rt, &format!("browse-row-{second}"))?;
    press(&mut f.rt, Key::Text("-".into()), Mods::default());
    let buried =
        f.rt.state
            .store
            .card(second)
            .map_err(|error| error.to_string())?
            .ok_or("missing card")?;
    assert_eq!(
        buried.queue,
        ranki_model::CardQueue::ManuallyBuried,
        "the shortcut buries the focused card"
    );
    Ok(())
}

#[test]
fn burying_a_mixed_selection_leaves_the_suspended_card_alone()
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
    let card = |f: &Fixture, id: ranki_model::Id| {
        f.rt.state.store.card(id).unwrap().unwrap()
    };

    // Seeded on the store so the two clicks below land on one unrefreshed
    // table, the way a user picks the rows before choosing Bury.
    let mut suspended = card(&f, ids[0]);
    suspended.queue = CardQueue::Suspended;
    f.rt.state
        .store
        .update_card(&suspended, 1)
        .map_err(|error| error.to_string())?;
    let stamp = card(&f, ids[0]).modified;

    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{}", ids[1]),
        Mods {
            shift: true,
            ..Mods::default()
        },
    )?;
    press(&mut f.rt, Key::Text("-".into()), Mods::default());

    assert_eq!(
        card(&f, ids[0]).queue,
        CardQueue::Suspended,
        "the suspended card keeps its suspension"
    );
    assert_eq!(card(&f, ids[1]).queue, CardQueue::ManuallyBuried);
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| { toast.text == "1 card buried" }),
        "the toast counts only the card the bury parked"
    );

    press(
        &mut f.rt,
        Key::Text("z".into()),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        card(&f, ids[1]).queue,
        CardQueue::New,
        "undo brings the buried card back"
    );
    assert_eq!(
        card(&f, ids[0]).modified,
        stamp,
        "undo never touches the suspended card"
    );
    Ok(())
}

#[test]
fn browse_rows_carry_no_checkbox_and_no_selection_bar() -> Result<(), String> {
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

    assert!(
        f.rt.find(&format!("browse-check-{}", ids[0])).is_none(),
        "a card row shows no checkbox"
    );
    assert!(
        f.rt.find("browse-selection").is_none(),
        "the bar above the table is gone"
    );
    assert!(f.rt.find("browse-select-all").is_none());
    assert!(f.rt.find("browse-selection-actions").is_none());
    assert!(f.rt.find("browse-selection-delete").is_none());

    // Without a checkbox the row itself tells a reader whether it is picked.
    let pressed = |f: &Fixture, id: ranki_model::Id| {
        let key = format!("browse-row-{id}");
        f.rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(key.as_str()))
            .and_then(|(_, node)| node.toggled())
    };
    let picked = |f: &Fixture| {
        f.rt.state
            .browse
            .selection
            .items()
            .iter()
            .filter(|id| ids.contains(id))
            .count()
    };
    assert_eq!(picked(&f), 1, "one card starts selected");

    click_key_with(
        &mut f.rt,
        &format!("browse-row-{}", ids[1]),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    assert_eq!(picked(&f), 2, "Ctrl click picks a second card");

    for id in &ids {
        let expected = if f.rt.state.browse.selection.contains(id) {
            Toggled::True
        } else {
            Toggled::False
        };
        assert_eq!(
            pressed(&f, *id),
            Some(expected),
            "row {id} reports its state"
        );
    }
    Ok(())
}

#[test]
fn browse_card_menu_moves_the_selection_and_refreshes_deck_counts()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    let archive =
        f.rt.state
            .store
            .create_deck("Archive")
            .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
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
        &format!("browse-row-{}", ids[1]),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    assert_eq!(f.rt.state.browse.selection.items().len(), 2);

    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-move")?;
    let archive_choice =
        f.rt.state
            .decks
            .iter()
            .position(|deck| deck.id == archive.id)
            .ok_or("the new deck is missing from the picker")?;
    click_key(&mut f.rt, "browse-deck-select-trigger")?;
    let field = by_key(&f.rt, "browse-deck-select-trigger");
    let listbox = by_key(&f.rt, "browse-deck-select-content");
    assert!(
        listbox.rect[2] >= field.rect[2],
        "the listbox is narrower than its field: {} < {}",
        listbox.rect[2],
        field.rect[2]
    );
    click_key(&mut f.rt, &format!("option{archive_choice}"))?;
    let trigger = by_key(&f.rt, "browse-deck-select-trigger");
    text_in(&f.rt, "Archive", &trigger);
    click_key(&mut f.rt, "browse-deck-move")?;

    for id in &ids {
        assert_eq!(
            f.rt.state.store.card(*id).unwrap().unwrap().deck_id,
            archive.id
        );
        let path =
            f.rt.state
                .browse
                .hits
                .iter()
                .find(|hit| hit.card_id == *id)
                .map(|hit| hit.deck_path.clone());
        assert_eq!(path.as_deref(), Some("Archive"), "the table reloaded");
    }
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Success && toast.text == "2 cards moved"
    }));

    let archive_id = archive.id;
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(STEP);
    let total =
        f.rt.state
            .decks
            .iter()
            .position(|deck| deck.id == archive_id)
            .and_then(|index| f.rt.state.decks_ui.stats.get(index))
            .map(|stats| stats.total_cards);
    assert_eq!(total, Some(2), "the deck screen recounts after the move");
    Ok(())
}

/// The prompt's list names a subdeck the way the preview's DECK text does.
#[test]
fn browse_move_prompt_names_a_subdeck_like_the_card_preview()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.state
        .store
        .create_deck("Parent::Child")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let card = f.cards[0];
    click_key(&mut f.rt, &format!("browse-row-{card}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{card}"))?;
    click_key(&mut f.rt, "browse-move")?;
    click_key(&mut f.rt, "browse-deck-select-trigger")?;

    let child =
        f.rt.state
            .decks
            .iter()
            .position(|deck| deck.name == "Parent::Child")
            .ok_or("the subdeck is missing from the picker")?;
    let option = by_key(&f.rt, &format!("option{child}"));
    text_in(&f.rt, "Parent › Child", &option);
    Ok(())
}

/// Pressing Move before a deck is chosen moves nothing.
#[test]
fn browse_move_prompt_waits_for_a_chosen_deck() -> Result<(), String> {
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
    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{}", ids[1]),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    let decks = |rt: &Rt| {
        ids.iter()
            .map(|id| rt.state.store.card(*id).unwrap().unwrap().deck_id)
            .collect::<Vec<_>>()
    };
    let before = decks(&f.rt);
    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-move")?;
    click_key(&mut f.rt, "browse-deck-move")?;
    assert_eq!(decks(&f.rt), before, "Move needs a chosen deck");
    let prompt = by_key(&f.rt, "browse-deck-prompt-dialog");
    assert_eq!(
        prompt.role, "dialog",
        "the prompt waits for a deck instead of closing"
    );
    Ok(())
}

/// Opening a prompt's listbox keeps the dialog behind it mounted in place. The
/// listbox mounts after the panel; before it, the panel would shift down the
/// layer and Rune would read the moved panel as new and fade it in again.
#[test]
fn browse_prompt_listboxes_open_without_remounting_the_dialog()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id = f.rt.state.browse.hits[0].card_id;
    for (action, trigger, panel, listbox) in [
        (
            "browse-note-type",
            "browse-note-type-select-trigger",
            "browse-note-type-prompt-dialog",
            "browse-note-type-select-content",
        ),
        (
            "browse-move",
            "browse-deck-select-trigger",
            "browse-deck-prompt-dialog",
            "browse-deck-select-content",
        ),
    ] {
        click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
        click_key(&mut f.rt, action)?;
        f.rt.frame(STEP);
        let mounted = |rt: &Rt| {
            rt.elements()
                .into_iter()
                .filter(|element| element.key.as_deref() == Some(panel))
                .collect::<Vec<_>>()
        };
        let before = mounted(&f.rt);
        assert_eq!(before.len(), 1, "{action}: the dialog starts mounted once");

        click_key(&mut f.rt, trigger)?;
        f.rt.frame(STEP);
        by_key(&f.rt, listbox);
        let after = mounted(&f.rt);
        assert_eq!(after.len(), 1, "{action}: the listbox reopened the dialog");
        assert!(
            !after[0].exiting,
            "{action}: the listbox sent the dialog out"
        );
        assert_eq!(
            after[0].path, before[0].path,
            "{action}: the dialog moved in the layer, so it remounts and flickers"
        );

        click_key(&mut f.rt, trigger)?;
        f.rt.frame(STEP);
        press(&mut f.rt, Key::Escape, Mods::default());
    }
    Ok(())
}

#[test]
fn browse_tag_prompt_takes_tags_on_each_space() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id = f.rt.state.browse.hits[0].card_id;
    let note = f.rt.state.store.card(id).unwrap().unwrap().note_id;

    click_key(&mut f.rt, &format!("browse-row-{id}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-add-tags")?;
    text(&mut f.rt, "hard ");
    text(&mut f.rt, "fun ");
    assert!(
        chip_removes(&f.rt, "fun"),
        "a space turns the word into a chip"
    );

    press(&mut f.rt, Key::Backspace, Mods::default());
    assert!(
        !chip_removes(&f.rt, "fun") && chip_removes(&f.rt, "hard"),
        "a backspace on the empty field drops the last chip"
    );

    press(&mut f.rt, Key::Enter, Mods::default());
    f.rt.frame(STEP);
    assert!(
        f.rt.find("browse-tags-input").is_none(),
        "Enter saves and closes the prompt"
    );

    let tags = f.rt.state.store.note(note).unwrap().unwrap().tags;
    assert_eq!(tags, vec![String::from("hard")]);
    Ok(())
}

/// Whether the prompt shows a chip with a remove button for `tag`.
fn chip_removes(rt: &Rt, tag: &str) -> bool {
    let label = format!("Remove {tag}");
    rt.elements().iter().any(|element| {
        !element.exiting
            && element.role == "button"
            && element.label.as_deref() == Some(label.as_str())
    })
}

#[test]
fn browse_card_menu_edits_the_tags_on_each_notes_cards() -> Result<(), String> {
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
    let notes = ids
        .iter()
        .map(|id| f.rt.state.store.card(*id).unwrap().unwrap().note_id)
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
    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-add-tags")?;
    assert!(
        f.rt.find("browse-tags-input").is_some(),
        "the menu opens the tag prompt"
    );
    click_key(&mut f.rt, "browse-tags-input")?;
    text(&mut f.rt, "hard");
    click_key(&mut f.rt, "browse-tags-save")?;
    f.rt.frame(STEP);

    for note in &notes {
        let tags = f.rt.state.store.note(*note).unwrap().unwrap().tags;
        assert_eq!(tags, vec![String::from("hard")]);
    }

    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-remove-tags")?;
    click_key(&mut f.rt, "browse-tags-input")?;
    text(&mut f.rt, "HARD");
    click_key(&mut f.rt, "browse-tags-save")?;
    f.rt.frame(STEP);

    for note in &notes {
        let tags = f.rt.state.store.note(*note).unwrap().unwrap().tags;
        assert!(tags.is_empty(), "tags match without case: {tags:?}");
    }
    Ok(())
}

#[test]
fn browse_context_menu_suspends_buries_and_restores_one_card()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let id =
        f.rt.state
            .browse
            .selection
            .primary()
            .copied()
            .ok_or("no selected card")?;
    let queue = |f: &Fixture, id: ranki_model::Id| {
        f.rt.state.store.card(id).unwrap().unwrap().queue
    };

    let (x, y) =
        f.rt.find(&format!("browse-question-{id}"))
            .ok_or("no card question")?;
    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    click_key(&mut f.rt, "browse-suspend")?;
    assert_eq!(queue(&f, id), CardQueue::Suspended);

    let (x, y) =
        f.rt.find(&format!("browse-question-{id}"))
            .ok_or("no card question")?;
    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    let stamp =
        f.rt.state
            .store
            .collection_modified()
            .map_err(|error| error.to_string())?;
    click_key(&mut f.rt, "browse-bury")?;
    assert_eq!(
        queue(&f, id),
        CardQueue::Suspended,
        "burying a suspended card leaves the suspension alone"
    );
    assert_eq!(
        f.rt.state.store.collection_modified().unwrap(),
        stamp,
        "burying a suspended card writes nothing"
    );
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Warning && toast.text == "Nothing to bury"
    }));

    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-unsuspend")?;
    assert_eq!(queue(&f, id), CardQueue::New, "unsuspend brings it back");

    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-bury")?;
    assert_eq!(queue(&f, id), CardQueue::ManuallyBuried);

    let stamp =
        f.rt.state
            .store
            .collection_modified()
            .map_err(|error| error.to_string())?;
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-bury")?;
    assert_eq!(
        f.rt.state.store.collection_modified().unwrap(),
        stamp,
        "burying a buried card writes nothing"
    );
    assert!(f.rt.state.toasts.iter().any(|toast| {
        toast.kind == ToastKind::Warning && toast.text == "Nothing to bury"
    }));

    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-unsuspend")?;
    assert_eq!(
        queue(&f, id),
        CardQueue::ManuallyBuried,
        "unsuspend leaves a buried card alone"
    );

    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-unbury")?;
    assert_eq!(queue(&f, id), CardQueue::New);
    Ok(())
}

#[test]
fn browse_bulk_suspend_clears_the_cards_from_the_queued_session()
-> Result<(), String> {
    let mut f = seed(3, no_save())?;
    start_review(&mut f);
    let queued =
        f.rt.state
            .review
            .queue
            .iter()
            .map(|card| card.id)
            .collect::<Vec<_>>();
    assert!(!queued.is_empty(), "the session queued a card");
    let target = queued[0];

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    click_key(&mut f.rt, &format!("browse-row-{target}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{target}"))?;
    click_key(&mut f.rt, "browse-suspend")?;

    assert_eq!(
        f.rt.state.store.card(target).unwrap().unwrap().queue,
        CardQueue::Suspended
    );
    assert!(
        !f.rt.state.review.queue.iter().any(|card| card.id == target),
        "the queued session drops the suspended card"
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

#[test]
fn browse_suspend_moves_the_review_stage_off_the_card() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    start_review(&mut f);
    let staged =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no staged card")?;

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    click_key(&mut f.rt, &format!("browse-row-{staged}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{staged}"))?;
    click_key(&mut f.rt, "browse-suspend")?;

    assert_eq!(
        f.rt.state.store.card(staged).unwrap().unwrap().queue,
        CardQueue::Suspended
    );
    assert_ne!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(staged),
        "the suspended card leaves the stage"
    );
    Ok(())
}

#[test]
fn browse_tag_edit_keeps_the_review_stage() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    start_review(&mut f);
    let staged =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no staged card")?;

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    click_key(&mut f.rt, &format!("browse-row-{staged}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{staged}"))?;
    click_key(&mut f.rt, "browse-add-tags")?;
    click_key(&mut f.rt, "browse-tags-input")?;
    text(&mut f.rt, "hard");
    click_key(&mut f.rt, "browse-tags-save")?;
    f.rt.frame(STEP);

    let note_id = f.rt.state.store.card(staged).unwrap().unwrap().note_id;
    assert_eq!(
        f.rt.state.store.note(note_id).unwrap().unwrap().tags,
        vec![String::from("hard")]
    );
    assert_eq!(
        f.rt.state.review.current.as_ref().map(|card| card.id),
        Some(staged),
        "a tag edit leaves the stage where it was"
    );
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

#[test]
fn browse_ctrl_z_moves_the_cards_back_to_their_deck() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    let archive =
        f.rt.state
            .store
            .create_deck("Archive")
            .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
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
    let home = f.rt.state.store.card(id).unwrap().unwrap().deck_id;
    let home_path =
        f.rt.state
            .browse
            .hits
            .iter()
            .find(|hit| hit.card_id == id)
            .map(|hit| hit.deck_path.clone());

    click_key(&mut f.rt, &format!("browse-row-{id}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-move")?;
    let choice =
        f.rt.state
            .decks
            .iter()
            .position(|deck| deck.id == archive.id)
            .ok_or("the new deck is missing from the picker")?;
    click_key(&mut f.rt, "browse-deck-select-trigger")?;
    click_key(&mut f.rt, &format!("option{choice}"))?;
    click_key(&mut f.rt, "browse-deck-move")?;
    assert_eq!(
        f.rt.state.store.card(id).unwrap().unwrap().deck_id,
        archive.id
    );

    ctrl_z(&mut f.rt);
    assert_eq!(
        f.rt.state.store.card(id).unwrap().unwrap().deck_id,
        home,
        "the card is back in its deck"
    );
    let path =
        f.rt.state
            .browse
            .hits
            .iter()
            .find(|hit| hit.card_id == id)
            .map(|hit| hit.deck_path.clone());
    assert_eq!(path, home_path, "the table reloaded");
    Ok(())
}

#[test]
fn browse_ctrl_z_removes_a_tag_from_the_notes_that_lacked_it()
-> Result<(), String> {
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
    let notes = ids
        .iter()
        .map(|id| f.rt.state.store.card(*id).unwrap().unwrap().note_id)
        .collect::<Vec<_>>();
    f.rt.state
        .store
        .edit_note_tags(&notes[..1], &[String::from("hard")], &[])
        .map_err(|error| error.to_string())?;

    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    click_key_with(
        &mut f.rt,
        &format!("browse-row-{}", ids[1]),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )?;
    click_key(&mut f.rt, &format!("browse-menu-{}", ids[0]))?;
    click_key(&mut f.rt, "browse-add-tags")?;
    click_key(&mut f.rt, "browse-tags-input")?;
    text(&mut f.rt, "hard");
    click_key(&mut f.rt, "browse-tags-save")?;
    f.rt.frame(STEP);
    for note in &notes {
        assert_eq!(
            f.rt.state.store.note(*note).unwrap().unwrap().tags,
            vec![String::from("hard")]
        );
    }

    ctrl_z(&mut f.rt);
    assert_eq!(
        f.rt.state.store.note(notes[0]).unwrap().unwrap().tags,
        vec![String::from("hard")],
        "the note that already had the tag keeps it"
    );
    assert!(
        f.rt.state
            .store
            .note(notes[1])
            .unwrap()
            .unwrap()
            .tags
            .is_empty(),
        "the note the prompt tagged loses it"
    );
    Ok(())
}

#[test]
fn browse_ctrl_z_suspends_and_unsuspends_from_the_selection()
-> Result<(), String> {
    let mut f = seed(2, no_save())?;
    start_review(&mut f);
    let queued =
        f.rt.state
            .review
            .queue
            .iter()
            .map(|card| card.id)
            .collect::<Vec<_>>();
    let id = *queued.first().ok_or("the session queued no card")?;

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    click_key(&mut f.rt, &format!("browse-row-{id}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{id}"))?;
    click_key(&mut f.rt, "browse-suspend")?;
    assert_eq!(
        f.rt.state.store.card(id).unwrap().unwrap().queue,
        CardQueue::Suspended
    );

    ctrl_z(&mut f.rt);
    assert_eq!(
        f.rt.state.store.card(id).unwrap().unwrap().queue,
        CardQueue::New,
        "the card is unsuspended again"
    );
    assert!(
        f.rt.state.review.queue.iter().any(|card| card.id == id),
        "the card is back in the session queue"
    );
    Ok(())
}

#[test]
fn browse_ctrl_z_does_nothing_without_a_write() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let stamp =
        f.rt.state
            .store
            .collection_modified()
            .map_err(|error| error.to_string())?;

    ctrl_z(&mut f.rt);
    assert_eq!(
        f.rt.state.store.collection_modified().unwrap(),
        stamp,
        "an undo without a write changes nothing"
    );
    Ok(())
}

/// A field with no space to break on wraps inside the preview panel instead of
/// drawing its lines under the border and off the phone.
#[test]
fn the_card_preview_wraps_a_long_field_inside_its_panel() -> Result<(), String>
{
    let mut f = seed(0, no_save())?;
    let model_id =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?
            .id;
    let question = "Language::Spanish::Grammar::Verbs::Irregular::Preterite::\
                    Stem changing::e to ie::Group A::Group B::Group C?";
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id,
            deck_id: f.deck,
            fields: vec![String::from(question), String::from("e to ie")],
            tags: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.update(|state, tx| state.goto(View::Browse, tx));
    rt.frame(STEP);
    expand_browse_decks(&mut rt)?;
    let id = rt
        .state
        .browse
        .selection
        .primary()
        .copied()
        .ok_or("no selected card")?;

    let panel = by_key(&rt, &format!("browse-detail-{id}")).rect;
    let front = by_key(&rt, "browse-preview-front");
    let drawn = front.text_size.ok_or("the field text has no drawn size")?;
    let edge = panel[0] + panel[2];
    assert!(
        front.rect[0] + drawn[0] <= edge + EPS,
        "the field draws {:.1} points from {:.1}, past the panel's edge at \
         {edge:.1}",
        drawn[0],
        front.rect[0]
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
fn browse_note_type_picker_offers_installed_types_only() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let typing =
        f.rt.state
            .models
            .iter()
            .find(|model| {
                StockModelKind::of(model) == Some(StockModelKind::BasicTyping)
            })
            .map(|model| model.id)
            .ok_or("the typing type is missing")?;
    f.rt.state
        .store
        .remove_model(typing)
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| state.reload_collection());
    f.rt.update(|state, tx| state.goto(View::AddCard, tx));
    f.rt.frame(STEP);
    assert!(
        f.rt.state.models.iter().any(|model| model.id == 0),
        "the add form lists the uninstalled stock type as a placeholder"
    );
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let card = f.rt.state.browse.hits[0].card_id;
    click_key(&mut f.rt, &format!("browse-row-{card}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{card}"))?;
    click_key(&mut f.rt, "browse-note-type")?;
    click_key(&mut f.rt, "browse-note-type-select-trigger")?;

    let offered =
        f.rt.state
            .models
            .iter()
            .filter(|model| model.id != 0 && !model.is_image_occlusion())
            .count();
    assert!(offered > 0);
    assert!(
        f.rt.find(&format!("option{}", offered - 1)).is_some(),
        "every installed type has an option"
    );
    assert!(
        f.rt.find(&format!("option{offered}")).is_none(),
        "an uninstalled stock type is not offered"
    );
    let occlusion =
        f.rt.state
            .models
            .iter()
            .find(|model| model.is_image_occlusion())
            .map(|model| model.name.clone())
            .ok_or("the occlusion type is missing")?;
    let prompt = by_key(&f.rt, "browse-note-type-prompt-dialog");
    assert!(
        !f.rt.elements().into_iter().any(|element| {
            !element.exiting
                && element.text.as_deref() == Some(occlusion.as_str())
                && contains(prompt.rect, element.rect)
        }),
        "the image occlusion type is not offered"
    );
    Ok(())
}

#[test]
fn browse_note_type_change_renders_a_staged_card_again() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    start_review(&mut f);
    let staged =
        f.rt.state
            .review
            .current
            .as_ref()
            .map(|card| card.id)
            .ok_or("no staged card")?;
    let note_id = f.rt.state.store.card(staged).unwrap().unwrap().note_id;
    assert_eq!(
        f.rt.state.review.note.as_ref().map(|note| note.id),
        Some(note_id)
    );
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let (choice, reversed) =
        note_type_choice(&f.rt, StockModelKind::BasicAndReversed)?;
    click_key(&mut f.rt, &format!("browse-row-{staged}"))?;
    click_key(&mut f.rt, &format!("browse-menu-{staged}"))?;
    click_key(&mut f.rt, "browse-note-type")?;
    click_key(&mut f.rt, "browse-note-type-select-trigger")?;
    click_key(&mut f.rt, &format!("option{choice}"))?;
    click_key(&mut f.rt, "browse-note-type-change")?;

    assert_eq!(
        f.rt.state.review.note.as_ref().map(|note| note.model_id),
        Some(reversed),
        "the stage draws the new type when Review returns"
    );
    f.rt.update(|state, tx| state.goto(View::Review, tx));
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.review.note.as_ref().map(|note| note.model_id),
        Some(reversed)
    );
    Ok(())
}

#[test]
fn browse_note_type_change_forgets_a_dropped_sibling_card() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let reversed =
        f.rt.state
            .store
            .ensure_model(StockModelKind::BasicAndReversed)
            .map_err(|error| error.to_string())?;
    let pair =
        f.rt.state
            .store
            .add_note(&NewNote {
                model_id: reversed.id,
                deck_id: f.deck,
                fields: vec![String::from("pair?"), String::from("pair!")],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    assert_eq!(pair.len(), 2, "the reversed type makes two cards");
    let sibling = pair[1];
    f.rt.update(|state, _| state.reload_collection());
    start_review(&mut f);
    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    expand_browse_decks(&mut f.rt)?;
    let (choice, basic) = note_type_choice(&f.rt, StockModelKind::Basic)?;
    click_key(&mut f.rt, &format!("browse-row-{}", pair[0]))?;
    click_key(&mut f.rt, &format!("browse-menu-{}", pair[0]))?;
    click_key(&mut f.rt, "browse-note-type")?;
    click_key(&mut f.rt, "browse-note-type-select-trigger")?;
    click_key(&mut f.rt, &format!("option{choice}"))?;
    click_key(&mut f.rt, "browse-note-type-change")?;

    let note_id = f.rt.state.store.card(pair[0]).unwrap().unwrap().note_id;
    assert_eq!(
        f.rt.state.store.note(note_id).unwrap().unwrap().model_id,
        basic
    );
    let session =
        f.rt.state
            .review
            .queue
            .iter()
            .chain(f.rt.state.review.pending.iter())
            .chain(f.rt.state.review.current.iter());
    assert!(
        !session.into_iter().any(|card| card.id == sibling),
        "a sibling card the new type dropped leaves the session"
    );
    Ok(())
}

/// Runs frames until the background write queue has nothing left to finish.
fn settle_writes(rt: &mut Rt) {
    let mut quiet: u8 = 0;
    for _ in 0..2000 {
        thread::sleep(Duration::from_millis(2));
        rt.frame(STEP);
        if rt.state.browse.queue.pending() > 0 {
            quiet = 0;
            continue;
        }
        // A frame that finds the queue empty after one that did too has
        // drained every outcome the worker pushed.
        quiet = quiet.saturating_add(1);
        if quiet == 2 {
            return;
        }
    }
    panic!("the writes never landed");
}

/// Ctrl Z reverses only the write it can see: while the newest one is still
/// owed, the entry on record describes the write before it.
#[test]
fn browse_ctrl_z_waits_for_the_write_it_cannot_see() -> Result<(), String> {
    let mut f = seed(8, no_save())?;
    let collection = f.rt.state.options.paths.collection.clone();
    f.rt.state.browse.queue = browse::Queue::background(&collection);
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
    // A row click moves the keyboard off the search field.
    click_key(&mut f.rt, &format!("browse-row-{}", ids[0]))?;
    select_every_card(&mut f.rt, &ids);
    let id = *f
        .rt
        .state
        .browse
        .selection
        .items()
        .first()
        .ok_or("nothing selected")?;

    // The first write lands, so its entry is the one on record.
    f.rt.update(|state, tx| {
        dispatch(state, UiAction::SetAside(SetAside::Bury), tx);
    });
    settle_writes(&mut f.rt);
    let buried = stored_queue(&collection, id)?;
    assert!(
        matches!(buried, CardQueue::Buried | CardQueue::ManuallyBuried),
        "the first write buried every selected card"
    );

    // A job the test holds open keeps the suspend behind it owed.
    let (release, gate) = mpsc::channel();
    let (entered, started) = mpsc::channel();
    let job: browse::Job = Box::new(move |_store| {
        let _ = entered.send(());
        let _ = gate.recv();
        browse::Outcome::default()
    });
    f.rt.update(|state, _| {
        assert!(
            state.browse.queue.submit(&mut *state.store, job).is_none(),
            "the held job runs on the worker"
        );
    });
    started
        .recv_timeout(Duration::from_secs(10))
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, tx| {
        dispatch(state, UiAction::SetAside(SetAside::Suspend), tx);
    });

    ctrl_z(&mut f.rt);
    assert_eq!(
        stored_queue(&collection, id)?,
        buried,
        "Ctrl Z reversed a write it cannot see yet"
    );

    release.send(()).map_err(|error| error.to_string())?;
    settle_writes(&mut f.rt);
    assert_eq!(
        stored_queue(&collection, id)?,
        CardQueue::Suspended,
        "the suspend landed"
    );

    // Now the entry on record is the suspend's, and Ctrl Z reverses it.
    ctrl_z(&mut f.rt);
    settle_writes(&mut f.rt);
    assert_eq!(
        stored_queue(&collection, id)?,
        buried,
        "the suspend is reversed and the bury stays"
    );
    Ok(())
}

/// Reads a card's queue from the collection file the worker writes.
fn stored_queue(path: &Path, id: ranki_model::Id) -> Result<CardQueue, String> {
    let store = ranki_storage::Collection::open(path)
        .map_err(|error| error.to_string())?;
    Ok(ranki_model::Store::card(&store, id)
        .map_err(|error| error.to_string())?
        .ok_or("the card is missing")?
        .queue)
}

/// Selects every card in `ids`, as a run of Ctrl clicks does.
fn select_every_card(rt: &mut Rt, ids: &[ranki_model::Id]) {
    rt.update(|state, _| {
        for id in ids {
            state.browse.selection.click(
                *id,
                ids,
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
        }
    });
}

/// A write the worker cannot run reports after the fact, and the table reads
/// the collection again instead of keeping what it showed.
#[test]
fn browse_reports_a_write_the_worker_could_not_run() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    let missing = f.dir.path().join("missing.anki2");
    f.rt.state.browse.queue = browse::Queue::background(&missing);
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
    // The confirm has to run without a frame between it and the check: the
    // worker can report the failure inside the next frame, which reads the
    // collection again and puts the row back.
    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    assert!(
        f.rt.state.browse.hits.iter().all(|hit| hit.card_id != id),
        "the row leaves the table at once"
    );
    f.rt.frame(STEP);

    settle_writes(&mut f.rt);
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Error
                && toast.text.contains("Could not save the change")),
        "the failure arrives as a toast"
    );
    assert!(
        f.rt.state.browse.hits.iter().any(|hit| hit.card_id == id),
        "the table reads the collection again"
    );
    assert!(
        f.rt.state.store.card(id).unwrap().is_some(),
        "the card is still in the collection"
    );
    Ok(())
}
