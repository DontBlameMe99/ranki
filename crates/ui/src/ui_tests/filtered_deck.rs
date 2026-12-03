//! The filtered deck dialog: its ordering listbox, its buttons and what
//! `Create deck` sends to the store.

use super::{Fixture, STEP, by_key, click_key, no_save, seed};
use crate::filtered_deck;
use ranki_model::{FilteredDeck, FilteredOrder};
use rune::TextEdit;

/// A decks screen with the create dialog open on a search that matches cards.
fn dialog() -> Result<Fixture, String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        filtered_deck::open_create(state);
        state.filtered_deck.search = TextEdit::new("is:new");
    });
    f.rt.frame(STEP);
    Ok(f)
}

fn created_definition(f: &Fixture) -> Result<FilteredDeck, String> {
    let deck =
        f.rt.state
            .selected
            .ok_or("no deck selected after creating one")?;
    f.rt.state
        .store
        .filtered_deck(deck)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| String::from("the created deck is not filtered"))
}

#[test]
fn the_ordering_row_lists_the_orders_and_takes_the_chosen_one()
-> Result<(), String> {
    let mut f = dialog()?;
    assert_eq!(f.rt.state.filtered_deck.order, FilteredOrder::Due);

    click_key(&mut f.rt, "filtered-deck-order-trigger")?;
    assert!(
        f.rt.state.filtered_deck.order_open,
        "the ordering listbox did not open"
    );

    click_key(&mut f.rt, "option2")?;
    assert_eq!(
        f.rt.state.filtered_deck.order,
        FilteredOrder::IntervalsAscending
    );
    assert!(
        !f.rt.state.filtered_deck.order_open,
        "the listbox stayed open after a choice"
    );
    Ok(())
}

#[test]
fn the_ordering_listbox_opens_as_wide_as_its_field() -> Result<(), String> {
    let mut f = dialog()?;
    click_key(&mut f.rt, "filtered-deck-order-trigger")?;
    f.rt.frame(STEP);

    let field = by_key(&f.rt, "filtered-deck-order-trigger");
    let listbox = by_key(&f.rt, "filtered-deck-order-content");
    assert!(
        listbox.rect[2] >= field.rect[2],
        "the listbox is narrower than its field: {} < {}",
        listbox.rect[2],
        field.rect[2]
    );
    Ok(())
}

#[test]
fn an_empty_second_search_sends_one_filter() -> Result<(), String> {
    let mut f = dialog()?;
    assert!(
        f.rt.state.filtered_deck.second_search.text.is_empty(),
        "the second search did not start empty"
    );

    click_key(&mut f.rt, "filtered-deck-create")?;
    let definition = created_definition(&f)?;
    assert_eq!(
        definition.terms.len(),
        1,
        "an empty second search still sent a second filter"
    );
    Ok(())
}

#[test]
fn a_filled_second_search_sends_two_filters() -> Result<(), String> {
    let mut f = dialog()?;
    f.rt.update(|state, _| {
        state.filtered_deck.second_search = TextEdit::new("tag:hard");
        state.filtered_deck.second_limit = TextEdit::new("20");
        state.filtered_deck.order = FilteredOrder::Lapses;
    });
    f.rt.frame(STEP);

    click_key(&mut f.rt, "filtered-deck-create")?;
    let definition = created_definition(&f)?;
    assert_eq!(definition.terms.len(), 2, "the second filter was dropped");
    let second = definition.terms.get(1).ok_or("no second term")?;
    assert_eq!(second.search, "tag:hard");
    assert_eq!(second.limit, 20);
    assert_eq!(second.order, FilteredOrder::Lapses);
    assert!(
        !f.rt.state.filtered_deck.is_open(),
        "the dialog stayed open after creating"
    );
    Ok(())
}

#[test]
fn creating_a_filtered_deck_shows_its_row_at_once() -> Result<(), String> {
    let mut f = dialog()?;
    f.rt.update(|state, _| {
        state.filtered_deck.name = TextEdit::new("Filtered: new");
    });
    f.rt.frame(STEP);

    click_key(&mut f.rt, "filtered-deck-create")?;
    assert!(
        f.rt.find("deck-row-Filtered: new").is_some(),
        "the new filtered deck is missing from the deck list"
    );
    assert!(
        f.rt.find("deck-row-Seeded").is_some(),
        "the deck that was already listed lost its row"
    );
    Ok(())
}

#[test]
fn opening_the_ordering_listbox_keeps_the_dialog_in_place() -> Result<(), String>
{
    let mut f = dialog()?;
    let mounted = |rt: &super::Rt| {
        rt.elements()
            .into_iter()
            .filter(|element| {
                element.key.as_deref() == Some("filtered-deck-modal")
            })
            .collect::<Vec<_>>()
    };
    let before = mounted(&f.rt);
    assert_eq!(before.len(), 1, "the dialog starts mounted once");

    click_key(&mut f.rt, "filtered-deck-order-trigger")?;
    f.rt.frame(STEP);

    let after = mounted(&f.rt);
    assert_eq!(
        after.len(),
        1,
        "the listbox reopened the dialog: {:?}",
        after
            .iter()
            .map(|element| &element.path)
            .collect::<Vec<_>>()
    );
    assert!(!after[0].exiting, "the listbox sent the dialog out");
    assert_eq!(
        after[0].path, before[0].path,
        "the dialog moved in the layer, so it remounts and flickers"
    );
    Ok(())
}
