//! The shortcuts sheet: rebinding, refusing, clearing, and resetting.

use super::{
    Fixture, Rt, STEP, by_key, click_key, no_save, press, seed, start_review,
};
use crate::app::keymap::Refusal;
use crate::app::{
    Confirmation, UiAction, View, dispatch,
    keymap::{self, Action},
};
use crate::review::Phase;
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

fn press_text(rt: &mut Rt, value: &str) {
    for ch in value.chars() {
        press(rt, Key::Text(ch.to_string()), Mods::default());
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
        listening.refusal,
        Some(Refusal::Held {
            sequence: String::from("1"),
            holder: Action::Again,
        })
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

#[test]
fn closing_the_sheet_drops_a_listening_row() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-again")?;
    click_row(&mut f.rt, "help-done")?;
    assert!(!f.rt.state.help_open);
    assert!(
        f.rt.state.nav.help_capture.is_none(),
        "closing the sheet drops the listening row"
    );
    press_text(&mut f.rt, "q");
    assert_eq!(
        f.rt.state.options.shortcuts.get("again"),
        None,
        "a key typed after closing changes nothing"
    );
    Ok(())
}

#[test]
fn save_note_refuses_a_bare_key() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-save_note")?;
    press_text(&mut f.rt, "q");
    assert_eq!(
        f.rt.state.options.shortcuts.get("save_note"),
        None,
        "a bare key stays in the field"
    );
    assert_eq!(
        f.rt.state
            .nav
            .help_capture
            .as_ref()
            .and_then(|listening| listening.refusal.clone()),
        Some(Refusal::NeedsModifier(String::from("q")))
    );
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.text.as_deref() == Some("Needs Ctrl or Alt"))
    );
    Ok(())
}

#[test]
fn a_phone_types_the_sequence_into_the_row() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let state = f.rt.state;
    f.rt = super::runtime_at(state, (390.0, 844.0));
    f.rt.frame(STEP);
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-again")?;
    assert!(
        f.rt.elements()
            .iter()
            .any(|element| element.key.as_deref() == Some("help-capture")),
        "a touch row shows a field instead of a key chip"
    );
    press_text(&mut f.rt, "ctrl+k");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(
        f.rt.state.options.shortcuts.get("again"),
        Some("ctrl+k"),
        "the typed sequence binds"
    );
    assert!(f.rt.state.nav.help_capture.is_none());
    assert!(f.rt.state.help_open, "submitting keeps the sheet up");
    Ok(())
}

#[test]
fn a_phone_refuses_a_shifted_digit() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let state = f.rt.state;
    f.rt = super::runtime_at(state, (390.0, 844.0));
    f.rt.frame(STEP);
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-again")?;
    press_text(&mut f.rt, "shift+2");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.options.shortcuts.get("again"), None);
    assert_eq!(
        f.rt.state
            .nav
            .help_capture
            .as_ref()
            .and_then(|listening| listening.refusal.clone()),
        Some(Refusal::ShiftedSymbol(String::from("shift+2")))
    );
    assert!(f.rt.elements().iter().any(
        |element| element.text.as_deref() == Some("Type the symbol itself")
    ));
    Ok(())
}

#[test]
fn a_phone_puts_a_refusal_on_its_own_line() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let state = f.rt.state;
    f.rt = super::runtime_at(state, (390.0, 844.0));
    f.rt.frame(STEP);
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-hard")?;
    press_text(&mut f.rt, "space");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(
        f.rt.state
            .nav
            .help_capture
            .as_ref()
            .and_then(|listening| listening.refusal.clone()),
        Some(Refusal::Held {
            sequence: String::from("space"),
            holder: Action::ShowAnswer,
        })
    );

    let row = by_key(&f.rt, "help-row-hard");
    let sheet = by_key(&f.rt, "help-modal");
    let in_row = |text: &str| {
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "text"
                    && element.path.starts_with(&format!("{}/", row.path))
                    && element.text.as_deref() == Some(text)
            })
            .ok_or_else(|| format!("the row loses {text:?}"))
    };
    let label = in_row("Hard")?;
    let reason = in_row("Used by Show answer / Good")?;
    let field = by_key(&f.rt, "help-capture");
    assert!(
        reason.rect[1] >= label.rect[1] + label.rect[3],
        "the refusal sits under the label: {:?} below {:?}",
        reason.rect,
        label.rect
    );
    for (name, element) in [("label", &label), ("reason", &reason)] {
        assert!(
            element.rect[0] >= row.rect[0]
                && element.rect[0] + element.rect[2]
                    <= row.rect[0] + row.rect[2],
            "the {name} stays inside its row: {:?} in {:?}",
            element.rect,
            row.rect
        );
        assert!(
            element.rect[1] >= sheet.rect[1]
                && element.rect[1] + element.rect[3]
                    <= sheet.rect[1] + sheet.rect[3],
            "the {name} stays inside the sheet: {:?} in {:?}",
            element.rect,
            sheet.rect
        );
    }
    assert!(
        reason.rect[1] >= field.rect[1] + field.rect[3],
        "the refusal clears the field: {:?} below {:?}",
        reason.rect,
        field.rect
    );
    Ok(())
}

#[test]
fn a_phone_accepts_the_displayed_page_key() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    let state = f.rt.state;
    f.rt = super::runtime_at(state, (390.0, 844.0));
    f.rt.frame(STEP);
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-again")?;
    press_text(&mut f.rt, "Page Up");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(
        f.rt.state.options.shortcuts.get("again"),
        Some("pageup"),
        "the displayed label parses"
    );
    Ok(())
}

#[test]
fn reset_refuses_a_default_another_row_uses() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, _| {
        state.options.shortcuts.insert("again", "q");
        state.options.shortcuts.insert("hard", "1");
    });
    open_help(&mut f);
    click_row(&mut f.rt, "help-reset-again")?;
    assert_eq!(
        f.rt.state.options.shortcuts.get("again"),
        Some("q"),
        "the reset is refused"
    );
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text == "1 is used by Hard"),
        "the sheet says why"
    );
    click_row(&mut f.rt, "help-reset-hard")?;
    assert_eq!(f.rt.state.options.shortcuts.get("hard"), None);
    Ok(())
}

#[test]
fn a_plain_enter_binding_is_refused() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-browse")?;
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.options.shortcuts.get("browse"), None);
    assert_eq!(
        f.rt.state
            .nav
            .help_capture
            .as_ref()
            .and_then(|listening| listening.refusal.clone()),
        Some(Refusal::Reserved {
            sequence: String::from("enter"),
            reason: "Enter shows the answer",
        })
    );
    Ok(())
}

#[test]
fn enter_reveals_even_with_a_browse_binding() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| {
        state.options.shortcuts.insert("browse", "enter");
    });
    start_review(&mut f);
    press(&mut f.rt, Key::Enter, Mods::default());
    assert_eq!(f.rt.state.review.phase, Phase::Answer);
    Ok(())
}

#[test]
fn a_modified_enter_can_bind_in_review() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| {
        state.options.shortcuts.insert("browse", "alt+enter");
    });
    start_review(&mut f);
    press(
        &mut f.rt,
        Key::Enter,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        f.rt.state.view,
        View::Browse,
        "Alt+Enter runs the bound Browse action"
    );
    Ok(())
}

/// A refusal moves the keycap, never the row: the row's text sits against the
/// sheet's edge, so a nudge there would carry it out of the frame.
#[test]
fn a_refused_row_keeps_its_content_inside_the_sheet() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    // The nudge is a motion, so pin animations on to draw its offsets.
    f.rt.update(|state, _| state.options.reduce_motion = Some(false));
    open_help(&mut f);
    click_row(&mut f.rt, "help-key-browse")?;
    press(&mut f.rt, Key::Text(String::from("1")), Mods::default());
    assert!(
        f.rt.state.nav.help_refused_at.is_some(),
        "the refusal is still nudging"
    );

    let clip = by_key(&f.rt, "help-scroll");
    let row = by_key(&f.rt, "help-row-browse");
    let prefix = format!("{}/", row.path);
    let inside = |element: &ElementInfo| {
        element.rect[0] >= clip.rect[0]
            && element.rect[0] + element.rect[2] <= clip.rect[0] + clip.rect[2]
    };
    let keycap = |rt: &Rt| {
        rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "text"
                    && element.path.starts_with(&prefix)
                    && element.text.as_deref() == Some("1")
            })
            .ok_or_else(|| String::from("the row loses its refused keycap"))
    };
    assert!(inside(&row), "the row stays in the sheet: {:?}", row.rect);
    let nudged = keycap(&f.rt)?;
    let children: Vec<_> = f
        .rt
        .elements()
        .into_iter()
        .filter(|element| !element.exiting && element.path.starts_with(&prefix))
        .collect();
    assert!(!children.is_empty(), "the row draws something");
    for element in children {
        assert!(
            inside(&element),
            "{:?} leaves the sheet: {:?} in {:?}",
            element
                .text
                .as_deref()
                .or(element.key.as_deref())
                .unwrap_or(element.role),
            element.rect,
            clip.rect
        );
    }

    // The nudge lands on the keycap alone, and the row holds its spot.
    for _ in 0..4 {
        f.rt.frame(STEP);
    }
    assert!(
        f.rt.state.nav.help_refused_at.is_none(),
        "the nudge lands on its own"
    );
    let rest = keycap(&f.rt)?;
    let moved = rest.rect[0] - nudged.rect[0];
    assert!(
        (moved - 6.0).abs() < 0.5,
        "the keycap returns {moved} points, not 6"
    );
    assert_eq!(
        by_key(&f.rt, "help-row-browse").rect,
        row.rect,
        "the row never moves"
    );
    Ok(())
}
