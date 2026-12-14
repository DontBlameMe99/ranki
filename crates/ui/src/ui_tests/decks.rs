//! Deck list screen: deck dialogs, header, summary, rows and the
//! virtualized table.

use super::{click_key, click_label, no_save, press, seed, text};
use crate::app::View;
use crate::study_ahead;
use rune::{Key, Mods};

#[test]
fn creating_renaming_and_removing_a_deck_through_dialogs() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "decks-create-button")?;
    assert!(f.rt.state.decks_ui.create_open);
    click_label(&mut f.rt, "Deck name")?;
    text(&mut f.rt, "Fresh");
    assert_eq!(f.rt.state.decks_ui.create_edit.text, "Fresh");
    click_key(&mut f.rt, "decks-create-submit")?;
    assert!(!f.rt.state.decks_ui.create_open);
    f.rt.frame(0.5);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    let fresh = decks
        .iter()
        .find(|deck| deck.name == "Fresh")
        .ok_or("created deck missing from store")?;
    let fresh_id = fresh.id;
    assert!(f.rt.find("deck-row-Fresh").is_some());

    click_key(&mut f.rt, &format!("decks-menu-{fresh_id}-trigger"))?;
    click_label(&mut f.rt, "Rename")?;
    assert_eq!(f.rt.state.decks_ui.rename, Some(fresh_id));
    click_label(&mut f.rt, "Deck name")?;
    for _ in 0..f.rt.state.decks_ui.rename_edit.text.len() {
        press(&mut f.rt, Key::Backspace, Mods::default());
    }
    text(&mut f.rt, "Renamed");
    click_key(&mut f.rt, "decks-rename-submit")?;
    f.rt.frame(0.5);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(decks.iter().any(|deck| deck.name == "Renamed"));
    assert!(f.rt.find("deck-row-Renamed").is_some());

    click_key(&mut f.rt, &format!("decks-menu-{fresh_id}-trigger"))?;
    click_label(&mut f.rt, "Remove")?;
    assert!(f.rt.state.confirmation.is_some());
    click_key(&mut f.rt, "confirm-primary")?;
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(!decks.iter().any(|deck| deck.id == fresh_id));
    assert!(f.rt.find("deck-row-Renamed").is_none());
    Ok(())
}

/// The seeded deck plus Alpha, Beta, and a Beta subdeck, folded shut.
fn three_decks() -> Result<(super::Fixture, ranki_model::Id), String> {
    let mut f = seed(1, no_save())?;
    for name in ["Alpha", "Beta", "Beta::Child"] {
        f.rt.state
            .store
            .create_deck(name)
            .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _tx| state.reload_collection());
    f.rt.frame(1.0);
    let beta =
        f.rt.state
            .store
            .decks()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|deck| deck.name == "Beta")
            .ok_or("Beta missing")?
            .id;
    Ok((f, beta))
}

fn cursor(f: &super::Fixture) -> Option<String> {
    f.rt.state.decks_ui.cursor.clone()
}

#[test]
fn arrows_move_the_cursor_and_enter_studies_the_selected_deck()
-> Result<(), String> {
    let (mut f, beta) = three_decks()?;
    assert_eq!(cursor(&f), None, "no cursor until an arrow moves it");
    press(&mut f.rt, Key::Down, Mods::default());
    assert_eq!(cursor(&f).as_deref(), Some("Alpha"));
    press(&mut f.rt, Key::Down, Mods::default());
    assert_eq!(cursor(&f).as_deref(), Some("Beta"));
    press(&mut f.rt, Key::Down, Mods::default());
    assert_eq!(
        cursor(&f).as_deref(),
        Some("Seeded"),
        "a folded subdeck is not a stop"
    );
    press(&mut f.rt, Key::Up, Mods::default());
    assert_eq!(cursor(&f).as_deref(), Some("Beta"));
    press(&mut f.rt, Key::Right, Mods::default());
    assert!(
        f.rt.state.expanded.contains("Beta"),
        "Right expands the cursor deck"
    );
    press(&mut f.rt, Key::Right, Mods::default());
    assert_eq!(
        cursor(&f).as_deref(),
        Some("Beta::Child"),
        "Right on an open deck steps into its first subdeck"
    );
    press(&mut f.rt, Key::Left, Mods::default());
    assert_eq!(
        cursor(&f).as_deref(),
        Some("Beta"),
        "Left on a shut leaf steps to its parent"
    );
    press(&mut f.rt, Key::Left, Mods::default());
    assert!(
        !f.rt.state.expanded.contains("Beta"),
        "Left folds the cursor deck shut"
    );
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.view, View::Review, "Enter studies from Decks");
    assert!(!f.rt.state.review.scope_all, "the session is one deck");
    assert_eq!(f.rt.state.selected, Some(beta), "the session is Beta");
    {
        // Up from no cursor selects the last visible deck.
        let (mut f, _) = three_decks()?;
        press(&mut f.rt, Key::Up, Mods::default());
        assert_eq!(cursor(&f).as_deref(), Some("Seeded"));
    }
    {
        // The study-ahead dialog blocks deck arrows and enter.
        let (mut f, beta) = three_decks()?;
        press(&mut f.rt, Key::Down, Mods::default());
        assert_eq!(cursor(&f).as_deref(), Some("Alpha"));
        f.rt.update(|state, _tx| study_ahead::open(state, beta));
        f.rt.frame(0.2);
        assert!(f.rt.state.study_ahead.is_open());
        press(&mut f.rt, Key::Down, Mods::default());
        assert_eq!(
            cursor(&f).as_deref(),
            Some("Alpha"),
            "Down behind the dialog does not move the cursor"
        );
        press(&mut f.rt, Key::Enter, Mods::default());
        assert_eq!(
            f.rt.state.view,
            View::Decks,
            "Enter behind the dialog does not study the cursor deck"
        );
    }
    Ok(())
}

#[test]
fn space_studies_the_cursor_deck_or_all_decks_without_one() -> Result<(), String>
{
    {
        let (mut f, _) = three_decks()?;
        press(&mut f.rt, Key::Text(" ".to_owned()), Mods::default());
        assert_eq!(f.rt.state.view, View::Review);
        assert!(
            f.rt.state.review.scope_all,
            "Space with no cursor studies every deck"
        );
    }
    {
        let (mut f, beta) = three_decks()?;
        press(&mut f.rt, Key::Down, Mods::default());
        press(&mut f.rt, Key::Down, Mods::default());
        press(&mut f.rt, Key::Text(" ".to_owned()), Mods::default());
        assert_eq!(f.rt.state.view, View::Review);
        assert!(
            !f.rt.state.review.scope_all,
            "Space with a cursor studies that deck"
        );
        assert_eq!(f.rt.state.selected, Some(beta));
    }
    Ok(())
}

#[test]
fn space_after_arrows_studies_the_cursor_not_a_clicked_button()
-> Result<(), String> {
    let (mut f, _) = three_decks()?;
    let alpha =
        f.rt.state
            .store
            .decks()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|deck| deck.name == "Alpha")
            .ok_or("Alpha missing")?
            .id;
    click_key(&mut f.rt, "decks-chevron-Beta")?;
    assert!(f.rt.state.expanded.contains("Beta"));
    f.rt.update(|_, tx| tx.focus("decks-chevron-Beta", true));
    f.rt.frame(0.2);
    press(&mut f.rt, Key::Down, Mods::default());
    assert_eq!(cursor(&f).as_deref(), Some("Alpha"));
    press(&mut f.rt, Key::Text(" ".to_owned()), Mods::default());
    assert_eq!(
        f.rt.state.view,
        View::Review,
        "Space studies the cursor deck instead of pressing the chevron again"
    );
    assert_eq!(f.rt.state.selected, Some(alpha));
    assert!(
        f.rt.state.expanded.contains("Beta"),
        "the chevron was not pressed again"
    );
    Ok(())
}

#[test]
fn the_search_field_keeps_its_arrows_and_filtering_clears_the_cursor()
-> Result<(), String> {
    let (mut f, _) = three_decks()?;
    press(&mut f.rt, Key::Down, Mods::default());
    press(&mut f.rt, Key::Down, Mods::default());
    assert_eq!(cursor(&f).as_deref(), Some("Beta"));
    click_key(&mut f.rt, "decks-search")?;
    text(&mut f.rt, "Alpha");
    f.rt.frame(0.5);
    assert_eq!(cursor(&f), None, "filtering Beta out clears the cursor");
    press(&mut f.rt, Key::Down, Mods::default());
    assert_eq!(
        cursor(&f),
        None,
        "Down in the search field does not move the cursor"
    );
    press(&mut f.rt, Key::Left, Mods::default());
    assert_eq!(cursor(&f), None, "Left stays in the search field too");
    assert_eq!(f.rt.state.decks_ui.search.text, "Alpha");
    Ok(())
}

#[test]
fn folding_an_ancestor_with_the_mouse_clears_a_hidden_cursor()
-> Result<(), String> {
    let (mut f, _) = three_decks()?;
    press(&mut f.rt, Key::Down, Mods::default());
    press(&mut f.rt, Key::Down, Mods::default());
    press(&mut f.rt, Key::Right, Mods::default());
    press(&mut f.rt, Key::Right, Mods::default());
    assert_eq!(cursor(&f).as_deref(), Some("Beta::Child"));
    click_key(&mut f.rt, "decks-chevron-Beta")?;
    f.rt.frame(0.5);
    assert_eq!(
        cursor(&f),
        None,
        "a cursor under a folded ancestor does not survive hidden"
    );
    Ok(())
}
