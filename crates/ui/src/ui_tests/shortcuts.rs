//! The shortcuts sheet: rebinding, refusing, clearing, and resetting.

use super::{Fixture, Rt, STEP, by_key, no_save, press, seed};
use crate::app::View;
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
    let row = if key == "help-done" {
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
fn navigation_letters_open_their_screens() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    for (key, view) in [
        ("s", View::Statistics),
        ("d", View::Decks),
        ("b", View::Browse),
        ("n", View::NoteTypes),
        ("t", View::Tags),
        ("a", View::AddCard),
    ] {
        press(&mut f.rt, Key::Text(key.to_owned()), Mods::default());
        assert_eq!(f.rt.state.view, view, "pressing {key}");
    }
    Ok(())
}

#[test]
fn shift_s_starts_studying_from_browse() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    press(&mut f.rt, Key::Text(String::from("b")), Mods::default());
    assert_eq!(f.rt.state.view, View::Browse);
    press(
        &mut f.rt,
        Key::Text(String::from("S")),
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.rt.state.view, View::Review);
    assert!(f.rt.state.review.current.is_some());
    Ok(())
}

#[test]
fn a_saved_binding_wins_over_the_study_default() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.state.options.shortcuts.insert("tags", "shift+s");
    press(
        &mut f.rt,
        Key::Text(String::from("S")),
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.rt.state.view, View::Tags);
    Ok(())
}
