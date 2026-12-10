//! Settings screen: the navigation shell and saved preferences.

use super::{
    EPS, STEP, by_key, click_key, click_label, create_collection, no_save,
    press, runtime_at, seed,
};
use crate::{
    SettingsSaver, ThemeChoice,
    app::{Launch, State, UiAction, View, dispatch},
    theme,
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

#[test]
fn turning_amoled_on_paints_a_black_page() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    click_key(&mut f.rt, "appearance-amoled")?;

    assert!(f.rt.state.options.amoled);
    assert_eq!(f.rt.state.theme(), theme::Theme::Amoled);
    assert_eq!(
        by_key(&f.rt, "settings-scroll").fill.hex(),
        "#000000ff",
        "the page backdrop is black"
    );
    let card = by_key(&f.rt, "settings-appearance");
    assert_eq!(card.fill.hex(), "#000000ff", "the card is black too");
    assert_eq!(
        card.border_color,
        Some(theme::amoled().surface0),
        "the card keeps its Mocha rim"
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
fn settings_and_the_window_state_survive_a_restart() -> Result<(), String> {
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
        state.options.ui_state.nav_width = Some(222.0);
        state.add.deck_id = Some(deck);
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
    assert_eq!(snapshot.ui_state.nav_width, Some(222.0));
    assert_eq!(snapshot.ui_state.add_card_deck, Some(deck));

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
    let restored = State::launch(Launch {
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
    assert_eq!(
        restored.nav.width(&restored),
        222.0,
        "the rail restores the width it was left at"
    );
    assert_eq!(
        restored.options.ui_state.add_card_deck,
        Some(deck),
        "the Add Card form keeps the deck it added to"
    );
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
        ("switch", "AMOLED"),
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

    // Tab past the AMOLED switch, the animation and math groups, and the
    // leech switch.
    for _ in 0..5 {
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

/// Scrolls the phone settings page until the field keyed `key` clears the header.
fn scroll_into_view(rt: &mut super::Rt, key: &str) -> bool {
    for _ in 0..40 {
        let rect = by_key(rt, key).rect;
        if rect[1] >= 160.0 && rect[1] + rect[3] <= 760.0 {
            return true;
        }
        rt.wheel(195.0, 400.0, -120.0);
        rt.frame(0.05);
    }
    false
}

/// A phone stacks a settings row's label above its control; the label focuses it.
#[test]
fn a_tap_on_a_settings_label_focuses_its_field() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    let mut rt = runtime_at(f.rt.state, (390.0, 844.0));
    rt.frame(STEP);
    for (key, label) in [
        ("study-threshold", "Leech threshold"),
        ("study-rollover", "Next day starts at"),
        ("backup-keep", "Keep backups"),
    ] {
        assert!(scroll_into_view(&mut rt, key), "{key} never came into view");
        let control = rt
            .elements()
            .into_iter()
            .filter(|element| element.text.as_deref() == Some(label))
            .min_by(|left, right| left.rect[1].total_cmp(&right.rect[1]))
            .ok_or_else(|| format!("no {label} label"))?;
        let point = (
            control.rect[0] + control.rect[2] * 0.5,
            control.rect[1] + control.rect[3] * 0.5,
        );
        rt.touch(1, rune::TouchPhase::Started, point.0, point.1, 1.0);
        rt.touch(1, rune::TouchPhase::Ended, point.0, point.1, 1.06);
        rt.frame(0.1);
        let focused = rt
            .elements()
            .into_iter()
            .find(|element| element.focused && !element.exiting)
            .ok_or_else(|| format!("the {label} label focused nothing"))?;
        assert!(
            focused.path.contains(key),
            "the {label} label focused {:?}",
            focused.path
        );
    }
    Ok(())
}
