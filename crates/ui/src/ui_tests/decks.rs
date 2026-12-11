//! Deck list screen: deck dialogs, header, summary, rows and the
//! virtualized table.

use super::{click_key, click_label, no_save, placed, press, seed, text};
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

#[test]
fn decks_manage_button_opens_the_menu_on_press_down() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let deck =
        f.rt.state
            .store
            .decks()
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .ok_or("no seeded deck")?;
    let (x, y) =
        f.rt.find(&format!("decks-menu-{}-trigger", deck.id))
            .ok_or("no menu button")?;
    f.rt.pointer_down(x, y);
    f.rt.frame(0.05);
    assert!(
        f.rt.state.decks_ui.menu.is_some(),
        "the manage button opens the menu on press down, like a right click"
    );
    f.rt.pointer_up(x, y);
    f.rt.frame(0.05);
    assert!(
        f.rt.state.decks_ui.menu.is_some(),
        "the release leaves it open"
    );
    Ok(())
}

#[test]
fn opening_and_closing_a_deck_both_animate_their_rows() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.state
        .store
        .create_deck("Seeded::Child A")
        .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .create_deck("Seeded::Child B")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _tx| state.reload_collection());
    f.rt.frame(1.0);
    assert!(
        f.rt.find("deck-row-Seeded::Child A").is_none(),
        "deck starts closed"
    );

    click_key(&mut f.rt, "decks-chevron-Seeded")?;
    f.rt.frame(1.0);
    assert!(f.rt.find("deck-row-Seeded::Child A").is_some(), "deck open");

    click_key(&mut f.rt, "decks-chevron-Seeded")?;
    let closing =
        f.rt.elements()
            .iter()
            .filter(|element| {
                element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("deck-row-Seeded::"))
            })
            .count();
    assert_eq!(closing, 2, "closing folds both subdecks out");
    f.rt.frame(1.0);
    assert!(
        f.rt.find("deck-row-Seeded::Child A").is_none(),
        "deck closed"
    );

    click_key(&mut f.rt, "decks-chevron-Seeded")?;
    let rows: Vec<_> =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("deck-row-Seeded::"))
            })
            .collect();
    assert_eq!(rows.len(), 2, "opening shows both subdecks");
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
    let landed_key = travelling.key.as_deref().unwrap_or_default();

    f.rt.frame(1.0);
    let landed =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting && element.key.as_deref() == Some(landed_key)
            })
            .ok_or("opened row missing")?;
    assert!(
        landed.opacity > 0.999 && placed(&landed),
        "opened rows land"
    );
    Ok(())
}
