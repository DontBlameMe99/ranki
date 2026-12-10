//! Popup dismissal: the header X, and a press on the background.

use super::{Rt, STEP, by_key, click_key, no_save, seed, text};
use crate::{
    app::{UiAction, View, dispatch},
    filtered_deck,
};
use ranki_model::{NewNote, StockModelKind};
use rune::{Key, KeyEvent, Mods};

/// A press in the window's top left corner, clear of every surface.
fn click_background(rt: &mut Rt) {
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    rt.frame(0.05);
}

fn has_key(rt: &Rt, key: &str) -> bool {
    rt.elements()
        .iter()
        .any(|element| !element.exiting && element.key.as_deref() == Some(key))
}

/// The ordering listbox inside the filtered deck dialog closes first, and the
/// dialog stays.
#[test]
fn the_background_closes_the_open_dropdown_before_the_dialog()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| filtered_deck::open_create(state));
    f.rt.frame(STEP);
    f.rt.update(|state, _| state.filtered_deck.order_open = true);
    f.rt.frame(STEP);
    click_background(&mut f.rt);
    assert!(
        !f.rt.state.filtered_deck.order_open,
        "the background press closes the dropdown"
    );
    assert!(
        f.rt.state.filtered_deck.is_open(),
        "the dialog stays open behind it"
    );
    Ok(())
}

/// The deck picker closes on a press beside it.
#[test]
fn a_press_beside_the_deck_picker_closes_it() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-deck-picker")?;
    assert!(has_key(&f.rt, "add-deck-0"), "the button opens the picker");
    click_background(&mut f.rt);
    assert!(
        !has_key(&f.rt, "add-deck-0"),
        "the press beside the picker closes it"
    );
    assert!(
        has_key(&f.rt, "add-deck-picker"),
        "the form stays on screen behind it"
    );
    Ok(())
}

/// The tag suggestions close on a press beside them, and that press still
/// reaches what it hit.
#[test]
fn a_press_beside_the_tag_suggestions_closes_them() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: f.deck,
            fields: vec![String::from("Q"), String::from("A")],
            tags: vec![String::from("spanish")],
        })
        .map_err(|error| error.to_string())?;
    f.rt.state.reload_collection();
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-tags-input")?;
    text(&mut f.rt, "sp");
    assert!(
        has_key(&f.rt, "add-tag-popup"),
        "typing opens the suggestions"
    );

    click_key(&mut f.rt, "add-deck-picker")?;
    assert!(
        !has_key(&f.rt, "add-tag-popup"),
        "the press beside the suggestions closes them"
    );
    assert!(
        has_key(&f.rt, "add-deck-0"),
        "the press still opens what it hit"
    );
    Ok(())
}

/// The shell draws an overlay whole on the frame it opens: the dim, the
/// surface, and the rows inside it. Rune fades each new element in by default,
/// so without it the pieces arrive on different frames and the popup reads as a
/// flicker on its way in.
#[test]
fn a_popup_lands_whole_on_the_frame_it_opens() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Settings, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "nav-Shortcuts")?;
    assert!(f.rt.state.help_open, "the rail opens the sheet");
    for key in ["help-layer", "help-backdrop", "help-modal", "help-done"] {
        let element = by_key(&f.rt, key);
        assert_eq!(
            element.opacity, 1.0,
            "{key} is still fading in on the frame it opens"
        );
    }
    Ok(())
}

/// A popup menu leaves on the frame it closes. A fade would hold a surface the
/// press just dismissed over the screen for a quarter second.
#[test]
fn a_closed_menu_leaves_no_fade_behind() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let deck = f.deck;
    let menu = format!("decks-menu-{deck}-menu");
    click_key(&mut f.rt, &format!("decks-menu-{deck}-trigger"))?;
    assert!(has_key(&f.rt, &menu), "the button opens the menu");

    f.rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    f.rt.frame(1.0 / 60.0);
    assert!(!has_key(&f.rt, &menu), "Escape closes the menu");
    let fading =
        f.rt.elements()
            .into_iter()
            .filter(|element| element.exiting)
            .map(|element| element.key.unwrap_or(element.path))
            .collect::<Vec<_>>();
    assert!(
        fading.is_empty(),
        "the closed menu still fades out: {fading:?}"
    );
    Ok(())
}
