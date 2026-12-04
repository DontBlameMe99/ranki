//! The shortcuts sheet: rebinding, refusing, clearing, and resetting.

use super::{Fixture, Rt, STEP, by_key, click_key, no_save, press, seed};
use crate::app::{
    Confirmation, UiAction, View, dispatch,
    keymap::{self, Action},
};
use rune::{ElementInfo, Key, Mods};

fn open_help(f: &mut Fixture) {
    f.rt.update(|state, _| state.help_open = true);
    f.rt.frame(STEP);
}

/// A row's key element, scrolled into the sheet when it starts below the fold.
fn row_in_view(rt: &mut Rt, key: &str) -> Result<ElementInfo, String> {
    let sheet = by_key(rt, "help-modal");
    let top = sheet.rect[1] + 96.0;
    let bottom = sheet.rect[1] + sheet.rect[3] - 64.0;
    let mut steps: usize = 0;
    loop {
        let row = by_key(rt, key);
        if row.rect[1] >= top && row.rect[1] + row.rect[3] <= bottom {
            return Ok(row);
        }
        assert!(steps < 40, "{key} never reached the sheet's view");
        rt.wheel(
            sheet.rect[0] + sheet.rect[2] * 0.5,
            sheet.rect[1] + sheet.rect[3] * 0.5,
            -120.0,
        );
        rt.frame(0.05);
        steps = steps.saturating_add(1);
    }
}

fn click_row(rt: &mut Rt, key: &str) -> Result<(), String> {
    let row = if key == "help-restore" || key == "help-done" {
        by_key(rt, key)
    } else {
        row_in_view(rt, key)?
    };
    rt.pointer_down(
        row.rect[0] + row.rect[2] * 0.5,
        row.rect[1] + row.rect[3] * 0.5,
    );
    rt.pointer_up(
        row.rect[0] + row.rect[2] * 0.5,
        row.rect[1] + row.rect[3] * 0.5,
    );
    rt.frame(0.05);
    Ok(())
}

#[test]
fn pressing_a_key_binds_it_to_the_listening_row() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-again")?;
    assert!(
        f.rt.state.nav.help_capture.is_some(),
        "the row listens after a press"
    );
    press(&mut f.rt, Key::Text(String::from("q")), Mods::default());
    assert_eq!(f.rt.state.options.shortcuts.get("again"), Some("q"));
    assert!(
        f.rt.state.nav.help_capture.is_none(),
        "the row stops listening"
    );
    let cap = by_key(&f.rt, "help-key-again");
    assert_eq!(cap.text.as_deref(), None);
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.text.as_deref() == Some("Q")),
        "the keycap shows the new key"
    );
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.key.as_deref() == Some("help-reset-again")),
        "a changed row offers a reset"
    );
    Ok(())
}

#[test]
fn a_taken_key_is_refused_and_names_its_holder() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-browse")?;
    press(&mut f.rt, Key::Text(String::from("1")), Mods::default());
    assert_eq!(
        f.rt.state.options.shortcuts.get("browse"),
        None,
        "the taken key does not bind"
    );
    let listening =
        f.rt.state
            .nav
            .help_capture
            .as_ref()
            .ok_or("the row keeps listening")?;
    assert_eq!(
        listening.conflict.as_ref().map(|(_, taken)| *taken),
        Some(Action::Again)
    );
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.text.as_deref() == Some("Used by Again")),
        "the sheet names the holder"
    );

    press(&mut f.rt, Key::Text(String::from("w")), Mods::default());
    assert_eq!(f.rt.state.options.shortcuts.get("browse"), Some("w"));
    Ok(())
}

#[test]
fn backspace_clears_a_shortcut_and_escape_cancels() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-bury")?;
    press(&mut f.rt, Key::Backspace, Mods::default());
    assert_eq!(f.rt.state.options.shortcuts.get("bury"), Some(""));

    click_row(&mut f.rt, "help-key-again")?;
    press(&mut f.rt, Key::Escape, Mods::default());
    assert!(
        f.rt.state.nav.help_capture.is_none(),
        "Escape cancels the rebind"
    );
    assert!(f.rt.state.help_open, "Escape leaves the sheet up");
    assert_eq!(f.rt.state.options.shortcuts.get("again"), None);
    Ok(())
}

#[test]
fn a_changed_row_resets_and_restore_defaults_asks_first() -> Result<(), String>
{
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, _| {
        state.options.shortcuts.insert("again", "q");
        state.options.shortcuts.insert("browse", "w");
    });
    open_help(&mut f);
    click_row(&mut f.rt, "help-reset-again")?;
    assert_eq!(f.rt.state.options.shortcuts.get("again"), None);
    assert_eq!(f.rt.state.options.shortcuts.get("browse"), Some("w"));

    click_row(&mut f.rt, "help-restore")?;
    assert!(
        !f.rt.state.help_open,
        "the sheet steps aside for the confirm"
    );
    assert!(
        matches!(
            f.rt.state.confirmation,
            Some(Confirmation::RestoreShortcuts)
        ),
        "restore asks first"
    );
    f.rt.update(|state, tx| dispatch(state, UiAction::Confirm, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.options.shortcuts.get("browse"), None);
    assert!(f.rt.state.options.shortcuts.is_empty());
    Ok(())
}

#[test]
fn a_rebound_key_moves_between_screens() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-browse")?;
    press(&mut f.rt, Key::Text(String::from("w")), Mods::default());
    click_key(&mut f.rt, "help-done")?;
    assert!(!f.rt.state.help_open);

    press(&mut f.rt, Key::Text(String::from("b")), Mods::default());
    assert_eq!(
        f.rt.state.view,
        View::Decks,
        "the old key no longer browses"
    );
    press(&mut f.rt, Key::Text(String::from("w")), Mods::default());
    assert_eq!(f.rt.state.view, View::Browse, "the new key browses");
    Ok(())
}

#[test]
fn every_row_lists_the_key_its_action_uses() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, _| {
        state.options.shortcuts.insert("again", "q");
    });
    open_help(&mut f);
    for action in Action::ALL {
        let found = f.rt.elements().into_iter().any(|element| {
            element.key.as_deref()
                == Some(format!("help-row-{}", action.id()).as_str())
        });
        assert!(found, "the sheet lists {}", action.label());
    }
    let expected = keymap::display(keymap::key(
        &f.rt.state.options.shortcuts,
        Action::Again,
    ));
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.text.as_deref() == Some(expected.as_str())),
        "Again shows {expected}"
    );
    Ok(())
}
