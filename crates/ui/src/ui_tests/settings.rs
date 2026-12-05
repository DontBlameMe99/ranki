//! Settings screen: the navigation shell and saved preferences.

use super::{
    EPS, STEP, by_key, click_key, click_label, create_collection, no_save,
    press, runtime_at, seed,
};
use crate::{
    SettingsSaver, ThemeChoice, add_card,
    app::{Launch, State, UiAction, View, dispatch},
};
use ranki_model::Settings;
use ranki_model::config::apply_ui_settings;
use rune::{Key, Mods};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[test]
fn picking_a_theme_segment_saves_the_setting() -> Result<(), String> {
    let saved_settings: Arc<Mutex<Vec<Settings>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saver: SettingsSaver = Arc::new({
        let sink = Arc::clone(&saved_settings);
        move |settings| {
            sink.lock()
                .map_err(|error| error.to_string())?
                .push(settings.clone());
            Ok(())
        }
    });
    let mut f = seed(1, saver)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Settings);

    click_label(&mut f.rt, "Light")?;
    assert_eq!(f.rt.state.options.theme, ThemeChoice::Light);
    let values = saved_settings.lock().map_err(|error| error.to_string())?;
    assert_eq!(
        values.last().map(|settings| settings.theme),
        Some(ThemeChoice::Light)
    );
    Ok(())
}

/// An element's presented fill, border and ink.
type Colors = (rune::Color, Option<rune::Color>, Option<rune::Color>);

/// Every element's colours in one frame, keyed by path so a later frame
/// compares like with like.
type Frame = BTreeMap<String, Colors>;

/// The colours one frame paints.
fn colors(rt: &super::Rt) -> Frame {
    rt.elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .map(|element| {
            (
                element.path,
                (element.fill, element.border_color, element.text_color),
            )
        })
        .collect()
}

/// Says when a frame paints part of the switch: one theme or the other, never
/// some elements in each.
fn switched_together(
    frames: &[Frame],
    before: &Frame,
    settled: &Frame,
) -> Result<(), String> {
    for (index, frame) in frames.iter().enumerate() {
        if frame != before && frame != settled {
            let done = frame
                .iter()
                .filter(|(path, colors)| settled.get(*path) == Some(*colors))
                .count();
            return Err(format!(
                "frame {index} painted {done} of {} elements in the new theme",
                frame.len()
            ));
        }
    }
    Ok(())
}

/// Half a second of frames, and the colours the screen settles on.
fn painted(rt: &mut super::Rt) -> (Vec<Frame>, Frame) {
    let frames = (0..40)
        .map(|_| {
            rt.frame(1.0 / 60.0);
            colors(rt)
        })
        .collect();
    let settled = colors(rt);
    (frames, settled)
}

#[test]
fn a_picked_theme_paints_every_element_on_one_frame() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    let dark = colors(&f.rt);

    f.rt.update(|state, tx| {
        dispatch(state, UiAction::SetTheme(ThemeChoice::Light), tx);
    });
    let (frames, settled) = painted(&mut f.rt);

    assert_ne!(settled, dark, "the picked theme reaches the screen");
    switched_together(&frames, &dark, &settled)
}

#[test]
fn a_desktop_appearance_switch_paints_every_element_on_one_frame()
-> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| {
        state.options.theme = ThemeChoice::System;
        dispatch(state, UiAction::OpenSettings, tx);
    });
    f.rt.frame(STEP);
    let dark = colors(&f.rt);

    f.rt.set_system_dark(false);
    let (frames, settled) = painted(&mut f.rt);

    assert_ne!(settled, dark, "the desktop's look reaches the screen");
    switched_together(&frames, &dark, &settled)
}

#[test]
fn a_theme_picked_after_a_light_launch_paints_every_element_on_one_frame()
-> Result<(), String> {
    let mut f = super::seed_on_light(0)?;
    f.rt.update(|state, tx| {
        state.options.theme = ThemeChoice::System;
        dispatch(state, UiAction::OpenSettings, tx);
    });
    f.rt.frame(STEP);
    let light = colors(&f.rt);

    f.rt.update(|state, tx| {
        dispatch(state, UiAction::SetTheme(ThemeChoice::Dark), tx);
    });
    let (frames, settled) = painted(&mut f.rt);

    assert_ne!(settled, light, "the picked theme reaches the screen");
    switched_together(&frames, &light, &settled)
}

#[test]
fn settings_keeps_the_navigation_shell() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    let rail = by_key(&f.rt, "nav-rail");
    let scroll = by_key(&f.rt, "settings-scroll");
    assert!(
        scroll.rect[0] >= rail.rect[0] + rail.rect[2],
        "settings overlaps the nav rail"
    );

    let mut mobile = runtime_at(f.rt.state, (390.0, 844.0));
    mobile.frame(STEP);
    let bar = by_key(&mobile, "mobile-nav");
    let scroll = by_key(&mobile, "settings-scroll");
    assert!(
        scroll.rect[1] + scroll.rect[3] <= bar.rect[1] + EPS,
        "settings overlaps the mobile tab bar"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test covers one save and restore cycle end to end"
)]
fn every_window_change_is_saved_once_and_restored() -> Result<(), String> {
    let writes: Arc<Mutex<Vec<Settings>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&writes);
    let saver: SettingsSaver = Arc::new(move |settings| {
        sink.lock()
            .map_err(|error| error.to_string())?
            .push(settings.clone());
        Ok(())
    });
    let mut f = seed(1, saver)?;
    let deck = f.deck;
    assert!(
        writes.lock().map_err(|error| error.to_string())?.is_empty(),
        "launch must not overwrite the saved state"
    );

    f.rt.update(|state, _tx| {
        state.options.theme = ThemeChoice::Light;
        state.options.reduce_motion = Some(true);
        state.options.sync.auto = false;
        state.decks_ui.search = rune::TextEdit::new("deck needle");
        state.browse.search = rune::TextEdit::new("card needle");
        state.browse.selection.select(deck);
        state.browse.expanded.insert("group".into());
        state.nav.set_expanded_width(Some(222.0));
        state.add.restore_draft(&ranki_model::AddCardUi {
            deck: Some(deck),
            model_index: 1,
            fields: vec![String::from("front")],
            tags: String::from("tag"),
            deck_filter: String::from("filter"),
            tag_chips: vec![String::from("chip")],
            color_hex: String::from("#fff"),
        });
    });
    f.rt.frame(STEP);

    let values = writes.lock().map_err(|error| error.to_string())?;
    assert_eq!(values.len(), 1, "one frame saves all changes together");
    let snapshot = values
        .last()
        .cloned()
        .ok_or_else(|| String::from("no save"))?;
    drop(values);

    assert_eq!(snapshot.theme, ThemeChoice::Light);
    assert_eq!(snapshot.reduce_motion, Some(true));
    assert!(!snapshot.sync.auto);
    assert_eq!(snapshot.ui_state.deck_query, "deck needle");
    assert_eq!(snapshot.ui_state.browse_query, "card needle");
    assert_eq!(snapshot.ui_state.browse_selected, Some(deck));
    assert_eq!(snapshot.ui_state.browse_expanded, ["group"]);
    assert_eq!(snapshot.ui_state.nav_expanded_width, Some(222.0));
    assert_eq!(snapshot.ui_state.add_card.fields, ["front"]);

    f.rt.frame(STEP);
    assert_eq!(
        writes.lock().map_err(|error| error.to_string())?.len(),
        1,
        "an unchanged frame does not write again"
    );

    let (dir, store, _, _) = create_collection(0)?;
    let mut config = ranki_model::Config::default();
    assert!(apply_ui_settings(&mut config, &snapshot));
    config.sync.enabled = snapshot.sync.enabled;
    config.sync.auto_sync = snapshot.sync.auto;
    config.sync.username.clone_from(&snapshot.sync.username);
    let mut options =
        ranki_model::Settings::resolve(&config, snapshot.paths.clone());
    options.ui_state = snapshot.ui_state.clone();
    let mut restored = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    assert_eq!(restored.options.theme, ThemeChoice::Light);
    assert_eq!(restored.options.reduce_motion, Some(true));
    assert!(!restored.options.sync.auto);
    assert_eq!(restored.decks_ui.search.text, "deck needle");
    assert_eq!(restored.browse.search.text, "card needle");
    assert_eq!(restored.browse.selection.primary().copied(), Some(deck));
    assert!(restored.browse.expanded.contains("group"));
    assert_eq!(restored.nav.expanded_width(), Some(222.0));
    assert_eq!(restored.add.draft().fields, ["front"]);
    add_card::refresh(&mut restored);
    assert_eq!(restored.add.draft().model_index, 1);
    drop(dir);
    Ok(())
}

#[test]
fn keyboard_focus_walks_the_settings_controls_in_order() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    // The two "System" stops are the theme and animation groups, each at its
    // selected segment.
    let walk = [
        ("radio", "System"),
        ("radio", "System"),
        ("radio", "LaTeX"),
        ("switch", "Mark leeches"),
        ("spinbutton", "Leech threshold"),
        ("radio", "Tag only"),
        ("spinbutton", "Next day starts at"),
    ];
    for (role, label) in walk {
        press(&mut f.rt, Key::Tab, Mods::default());
        let focused =
            f.rt.elements()
                .into_iter()
                .find(|element| element.focused && !element.exiting)
                .ok_or_else(|| {
                    format!("Tab left nothing focused, expected {label}")
                })?;
        assert_eq!(focused.role, role, "{label} role");
        assert_eq!(focused.label.as_deref(), Some(label), "{label} label");
        assert!(focused.focus_visible, "{label} shows a focus ring");
    }
    Ok(())
}

#[test]
fn keyboard_picks_and_steps_persist_the_setting() -> Result<(), String> {
    let saved_settings: Arc<Mutex<Vec<Settings>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saver: SettingsSaver = Arc::new({
        let sink = Arc::clone(&saved_settings);
        move |settings| {
            sink.lock()
                .map_err(|error| error.to_string())?
                .push(settings.clone());
            Ok(())
        }
    });
    let mut f = seed(0, saver)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    // Arrow keys walk the focused segment group.
    press(&mut f.rt, Key::Tab, Mods::default());
    press(&mut f.rt, Key::Left, Mods::default());
    assert_eq!(f.rt.state.options.theme, ThemeChoice::Dark);
    let values = saved_settings.lock().map_err(|error| error.to_string())?;
    assert_eq!(
        values.last().map(|settings| settings.theme),
        Some(ThemeChoice::Dark),
        "the keyboard pick is saved"
    );
    drop(values);

    // Tab past the animation and math groups and the leech switch.
    for _ in 0..4 {
        press(&mut f.rt, Key::Tab, Mods::default());
    }
    let focused =
        f.rt.elements()
            .into_iter()
            .find(|element| element.focused && !element.exiting)
            .ok_or("no focused control")?;
    assert_eq!(focused.label.as_deref(), Some("Leech threshold"));

    press(&mut f.rt, Key::Up, Mods::default());
    assert_eq!(f.rt.state.settings.leech_threshold, 9);
    assert_eq!(stored_threshold(&f)?, 9, "Up writes the preset");
    for _ in 0..2 {
        press(&mut f.rt, Key::Down, Mods::default());
    }
    assert_eq!(f.rt.state.settings.leech_threshold, 7);
    assert_eq!(stored_threshold(&f)?, 7, "Down writes the preset");
    assert_eq!(f.rt.state.settings.threshold.text(), "7");

    // A typed value waits for Enter or blur instead of rewriting the presets on
    // every keystroke.
    press(&mut f.rt, Key::Text("5".into()), Mods::default());
    assert_eq!(stored_threshold(&f)?, 7, "typing writes nothing yet");
    press(&mut f.rt, Key::Enter, Mods::default());
    let typed = f.rt.state.settings.threshold.as_i64().unwrap_or_default();
    assert_eq!(
        stored_threshold(&f)?,
        u32::try_from(typed).unwrap_or_default(),
        "Enter writes the typed value"
    );
    Ok(())
}

#[test]
fn settings_controls_show_the_hand() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    for key in ["appearance-theme", "study-action", "study-leech"] {
        // A quarter in, clear of the groove's gap between segments.
        let rect = by_key(&f.rt, key).rect;
        let (x, y) = (rect[0] + rect[2] * 0.25, rect[1] + rect[3] * 0.5);
        f.rt.pointer_move(x, y);
        f.rt.frame(0.0);
        assert_eq!(f.rt.cursor(), rune::Cursor::Pointer, "{key}");
    }
    Ok(())
}

fn stored_threshold(f: &super::Fixture) -> Result<u32, String> {
    f.rt.state
        .store
        .deck_presets()
        .map_err(|error| error.to_string())?
        .first()
        .map(|preset| preset.leech_threshold)
        .ok_or_else(|| String::from("no preset"))
}

#[test]
fn switch_thumb_lands_at_once_when_animations_are_off() -> Result<(), String> {
    let track = |reduce: bool| -> Result<Vec<f32>, String> {
        let mut f = seed(0, no_save())?;
        f.rt.update(|state, _| state.options.reduce_motion = Some(reduce));
        f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
        f.rt.frame(STEP);
        let before = f.rt.state.options.study.leech_enabled;
        click_key(&mut f.rt, "study-leech")?;
        assert_ne!(
            f.rt.state.options.study.leech_enabled, before,
            "the switch toggles"
        );
        let mut xs = Vec::new();
        for _ in 0..8 {
            xs.push(thumb_x(&f.rt)?);
            f.rt.frame(1.0 / 60.0);
        }
        Ok(xs)
    };
    let still = track(true)?;
    assert!(
        still
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() <= EPS),
        "the thumb lands at once with animations off: {still:?}"
    );
    let sliding = track(false)?;
    assert!(
        sliding
            .windows(2)
            .any(|pair| (pair[0] - pair[1]).abs() > EPS),
        "the thumb slides across frames with animations on: {sliding:?}"
    );
    Ok(())
}

/// The left edge of the switch's thumb under the study card.
fn thumb_x(rt: &super::Rt) -> Result<f32, String> {
    rt.elements()
        .into_iter()
        .find(|element| element.path.ends_with("study-leech/control/thumb"))
        .map(|element| element.rect[0])
        .ok_or_else(|| String::from("no switch thumb"))
}

#[test]
fn only_a_number_fields_step_buttons_show_the_hand() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    let cursor_at = |rt: &mut super::Rt, point: (f32, f32)| {
        rt.pointer_move(point.0, point.1);
        rt.frame(0.0);
        rt.cursor()
    };
    // Top to bottom, scrolling one way.
    for field in ["study-threshold", "study-rollover", "backup-keep"] {
        scroll_down_to(&mut f.rt, field)?;
        // The frame, the value, and the unit read as text, not as a button.
        let rect = by_key(&f.rt, field).rect;
        let frame = (rect[0] + 1.0, rect[1] + rect[3] * 0.5);
        assert_eq!(
            cursor_at(&mut f.rt, frame),
            rune::Cursor::Text,
            "{field} frame"
        );
        let parts = [
            ("input", rune::Cursor::Text),
            ("suffix", rune::Cursor::Text),
            ("increment", rune::Cursor::Pointer),
            ("decrement", rune::Cursor::Pointer),
        ];
        for (part, want) in parts {
            let rect = inside(&f.rt, field, part)?.rect;
            let point = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
            assert_eq!(cursor_at(&mut f.rt, point), want, "{field} {part}");
        }
    }
    Ok(())
}

#[test]
fn the_step_button_under_the_hand_steps_the_setting() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    scroll_down_to(&mut f.rt, "study-rollover")?;

    let before = f.rt.state.settings.rollover;
    let plus = inside(&f.rt, "study-rollover", "increment")?.rect;
    let point = (plus[0] + plus[2] * 0.5, plus[1] + plus[3] * 0.5);
    f.rt.pointer_down(point.0, point.1);
    f.rt.pointer_up(point.0, point.1);
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.settings.rollover,
        before + 1,
        "the plus steps the hour"
    );
    Ok(())
}

/// Scrolls the settings page down until the field keyed `field` sits in the window.
fn scroll_down_to(rt: &mut super::Rt, field: &str) -> Result<(), String> {
    for _ in 0..40 {
        let rect = by_key(rt, field).rect;
        if rect[1] >= 100.0 && rect[1] + rect[3] <= 760.0 {
            return Ok(());
        }
        rt.wheel(640.0, 400.0, -120.0);
        rt.frame(0.05);
    }
    Err(format!("{field} never came into view"))
}

/// The element keyed `key` inside the field keyed `field`.
fn inside(
    rt: &super::Rt,
    field: &str,
    key: &str,
) -> Result<rune::ElementInfo, String> {
    let prefix = format!("{}/", by_key(rt, field).path);
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.key.as_deref() == Some(key)
                && element.path.starts_with(&prefix)
        })
        .ok_or_else(|| format!("no {key} inside {field}"))
}

#[test]
fn a_popup_backdrop_keeps_the_arrow() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "add-deck-picker")?;
    f.rt.frame(STEP);
    let scrim = by_key(&f.rt, "add-popup-backdrop").rect;
    let point = (scrim[0] + 12.0, scrim[1] + scrim[3] - 8.0);
    f.rt.pointer_move(point.0, point.1);
    f.rt.frame(0.0);
    assert_eq!(
        f.rt.cursor(),
        rune::Cursor::Default,
        "the backdrop dismisses the popup without looking clickable"
    );
    Ok(())
}

/// A phone taps the field it sees, label and all: the kit names only the box, so a tap on
/// the label above it focused nothing and the field looked dead until it was tapped again.
#[test]
fn a_tap_on_the_username_label_focuses_its_field() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| {
        dispatch(state, UiAction::OpenSettings, tx);
        state.sync.signed_in = false;
    });
    f.rt.frame(STEP);
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.frame(STEP);
    for _ in 0..40 {
        let rect = by_key(&rt, "sync-sign-in").rect;
        if rect[1] >= 100.0 && rect[1] + rect[3] <= 760.0 {
            break;
        }
        rt.update(|_, tx| {
            tx.scroll_to_instant("settings-scroll", 0.0, f32::MAX);
        });
        rt.frame(0.05);
    }
    let editor = rt
        .elements()
        .into_iter()
        .find(|element| {
            element.role == "textbox"
                && element.path.contains("settings-sync")
                && element.rect[3] < 40.0
        })
        .ok_or("no Username editor")?;
    // The label sits just above the box the editor draws in.
    let point = (editor.rect[0] + editor.rect[2] * 0.5, editor.rect[1] - 6.0);
    rt.touch(1, rune::TouchPhase::Started, point.0, point.1, 1.0);
    rt.touch(1, rune::TouchPhase::Ended, point.0, point.1, 1.06);
    rt.frame(0.1);
    let focused = rt
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .ok_or("the label tap focused nothing")?;
    assert!(
        focused.path.contains("settings-sync"),
        "the tap focused {:?}",
        focused.path
    );
    Ok(())
}

/// The same box on the card the phone adds notes on.
#[test]
fn a_tap_on_an_add_card_field_label_focuses_it() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.frame(STEP);
    rt.update(|_, tx| tx.blur());
    rt.frame(STEP);
    let editor = add_editor(&rt, "add-field-0")?;
    let label = rt
        .elements()
        .into_iter()
        .filter(|element| element.text.as_deref() == Some("Front"))
        .min_by(|left, right| left.rect[1].total_cmp(&right.rect[1]))
        .ok_or("no first field label")?;
    let point = (label.rect[0] + label.rect[2] * 0.5, label.rect[1] + 6.0);
    rt.touch(1, rune::TouchPhase::Started, point.0, point.1, 1.0);
    rt.touch(1, rune::TouchPhase::Ended, point.0, point.1, 1.06);
    rt.frame(0.1);
    let focused = rt
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .ok_or("the field label focused nothing")?;
    assert_eq!(
        focused.path, editor.path,
        "the label focused the front editor"
    );
    Ok(())
}

/// The last label on the add card, whose field sits below the first screenful.
#[test]
fn a_tap_on_the_tags_label_focuses_its_field() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenAdd, tx));
    f.rt.frame(STEP);
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.frame(STEP);
    rt.update(|_, tx| tx.blur());
    rt.frame(STEP);
    for _ in 0..20 {
        let shown = rt.elements().into_iter().any(|element| {
            element.text.as_deref() == Some("Tags")
                && element.rect[1] >= 100.0
                && element.rect[1] + element.rect[3] <= 760.0
        });
        if shown {
            break;
        }
        rt.update(|_, tx| {
            tx.scroll_to_instant("add-scroll", 0.0, f32::MAX);
        });
        rt.frame(0.05);
    }
    let editor = add_editor(&rt, "add-tags-input")?;
    let label = rt
        .elements()
        .into_iter()
        .filter(|element| element.text.as_deref() == Some("Tags"))
        .min_by(|left, right| left.rect[1].total_cmp(&right.rect[1]))
        .ok_or("no tags label")?;
    let point = (label.rect[0] + label.rect[2] * 0.5, label.rect[1] + 6.0);
    rt.touch(1, rune::TouchPhase::Started, point.0, point.1, 1.0);
    rt.touch(1, rune::TouchPhase::Ended, point.0, point.1, 1.06);
    rt.frame(0.1);
    let focused = rt
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .ok_or("the tags label focused nothing")?;
    assert_eq!(focused.path, editor.path, "the label focused the tag entry");
    Ok(())
}

/// The editor at the bottom of the add card's `key`ed field.
fn add_editor(rt: &super::Rt, key: &str) -> Result<rune::ElementInfo, String> {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.path.contains(key)
                && element.path.ends_with("/input")
        })
        .ok_or_else(|| format!("no editor under {key}"))
}
