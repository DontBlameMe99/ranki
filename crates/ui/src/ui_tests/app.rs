//! App shell: navigation, shortcuts, screen transitions, motion and page
//! scrolling.

use super::{
    EPS, Fixture, Rt, STEP, by_key, click_key, click_label, contains,
    create_collection, expand_browse_decks, no_save, press, runtime_at, seed,
    start_review,
};
use crate::{
    Options, SettingsSaver, ThemeChoice,
    app::{self, Launch, State, View},
    decks, nav, pointer, theme,
};
use ranki_model::{DeckStats, Store};
use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime};
use std::sync::{Arc, Mutex};

/// Every snapshot the saver was given.
type Saves = Arc<Mutex<Vec<Options>>>;

fn saving_seed(count: usize) -> Result<(Fixture, Saves), String> {
    let recorded: Saves = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&recorded);
    let saver: SettingsSaver = Arc::new(move |settings| {
        sink.lock()
            .map_err(|error| error.to_string())?
            .push(settings.clone());
        Ok(())
    });
    Ok((seed(count, saver)?, recorded))
}

fn writes(saves: &Saves) -> Result<Vec<Options>, String> {
    saves
        .lock()
        .map(|values| values.clone())
        .map_err(|error| error.to_string())
}

/// A frame long enough for a coalesced write to become due.
const SETTLED: f64 = 0.6;

fn toast_view(state: &State, cx: &mut rune::Cx<State>) -> rune::El {
    nav::toasts(state, cx)
}

/// A runtime that draws only the toast stack, so any animating frame comes
/// from the toast itself rather than another screen.
fn toast_runtime(
    reduce_motion: bool,
) -> Result<(tempfile::TempDir, Rt), String> {
    let (dir, store, _, _) = create_collection(0)?;
    let options = Options {
        reduce_motion: Some(reduce_motion),
        ..Options::default()
    };
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    let mut rt =
        Runtime::new(state, toast_view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.frame(0.0);
    rt.update(|state, _tx| {
        state.toast(app::ToastKind::Success, "Saved");
    });
    rt.frame(0.05);
    rt.settle_all();
    Ok((dir, rt))
}

#[test]
fn the_help_sheet_swallows_navigation_keys() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| state.help_open = true);
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Text("d".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::Decks, "d does not navigate");
    assert!(f.rt.state.help_open, "the sheet stays up");
    press(&mut f.rt, Key::Escape, Mods::default());
    assert!(!f.rt.state.help_open, "Escape closes it");
    Ok(())
}

#[test]
fn the_rail_shortcuts_row_opens_the_help_sheet() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Settings, tx));
    f.rt.frame(STEP);
    click_key(&mut f.rt, "nav-Shortcuts")?;
    assert!(
        f.rt.state.help_open,
        "the rail opens the sheet off the study screen"
    );
    Ok(())
}

#[test]
fn a_short_window_keeps_the_bottom_rows_inside_the_rail() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (1280.0, 480.0));
    f.rt.frame(STEP);
    let rail = by_key(&f.rt, "nav-rail");
    let bottom = rail.rect[1] + rail.rect[3];
    for key in ["nav-Shortcuts", "nav-Settings"] {
        let row = by_key(&f.rt, key);
        assert!(
            row.rect[1] + row.rect[3] <= bottom + EPS,
            "{key} is clipped by the rail: {:?}",
            row.rect
        );
    }
    Ok(())
}

#[test]
fn clicking_the_nav_divider_toggles_the_rail_width() -> Result<(), String> {
    let f = seed(0, no_save())?;
    let mut rt = f.rt;
    let rail_width = |rt: &Rt| {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("nav-rail"))
            .map(|element| element.rect[2])
            .ok_or_else(|| "no nav rail".to_owned())
    };

    assert_eq!(rt.state.options.ui_state.nav_width, None);
    click_key(&mut rt, "nav-divider")?;
    assert_eq!(
        rt.state.options.ui_state.nav_width,
        Some(theme::NAV_WIDTH_MIN)
    );
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, theme::NAV_WIDTH_MIN);
    click_key(&mut rt, "nav-divider")?;
    assert_eq!(rt.state.options.ui_state.nav_width, Some(theme::NAV_WIDTH));
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, theme::NAV_WIDTH);

    let (x, y) = rt.find("nav-divider").ok_or("no nav divider")?;
    rt.pointer_down(x, y);
    rt.pointer_move(x + 24.0, y);
    rt.pointer_up(x + 24.0, y);
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, theme::NAV_WIDTH + 24.0);

    let wide = theme::NAV_WIDTH + 24.0;
    let (x, y) = rt.find("nav-divider").ok_or("no nav divider")?;
    rt.pointer_down(x, y);
    rt.pointer_move(x + theme::NAV_WIDTH_MIN - wide, y);
    rt.pointer_up(x + theme::NAV_WIDTH_MIN - wide, y);
    rt.frame(1.0);
    assert_eq!(
        rt.state.options.ui_state.nav_width,
        Some(theme::NAV_WIDTH_MIN)
    );
    click_key(&mut rt, "nav-divider")?;
    assert_eq!(rt.state.options.ui_state.nav_width, Some(wide));
    rt.frame(1.0);
    assert_eq!(rail_width(&rt)?, wide);

    // Four points of travel stays inside Rune's click slop.
    let (x, y) = rt.find("nav-divider").ok_or("no nav divider")?;
    rt.pointer_down(x, y);
    rt.pointer_move(x + 4.0, y);
    rt.pointer_up(x + 4.0, y);
    rt.frame(1.0);
    assert_eq!(rt.state.options.ui_state.nav_width, Some(wide));
    assert_eq!(rail_width(&rt)?, wide);
    Ok(())
}

#[test]
fn shortcuts_switch_between_decks_browse_add_and_settings() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let cases = [
        ('b', View::Browse),
        ('d', View::Decks),
        ('a', View::AddCard),
        (',', View::Settings),
        ('d', View::Decks),
    ];
    for (key, view) in cases {
        press(&mut f.rt, Key::Text(key.to_string()), Mods::default());
        assert_eq!(f.rt.state.view, view, "shortcut {key}");
    }
    Ok(())
}

#[test]
fn switching_screens_leaves_the_keyboard_free() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    for (nav, view) in [
        ("nav-Browse", View::Browse),
        ("nav-Tags", View::Tags),
        ("nav-Note types", View::NoteTypes),
        ("nav-add", View::AddCard),
        ("nav-Decks", View::Decks),
    ] {
        click_key(&mut f.rt, nav)?;
        f.rt.frame(STEP);
        assert_eq!(f.rt.state.view, view, "{nav} opens its screen");
        assert!(
            !f.rt
                .elements()
                .iter()
                .any(|element| element.focused && !element.exiting),
            "{nav} leaves nothing focused"
        );
    }
    Ok(())
}

#[test]
fn the_search_shortcut_focuses_the_search_on_every_screen() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    for (view, input) in [
        (View::Decks, "decks-search-input"),
        (View::Browse, "browse-search-input"),
        (View::Tags, "tags-search-input"),
    ] {
        f.rt.update(|state, tx| state.goto(view, tx));
        f.rt.frame(STEP);
        press(&mut f.rt, Key::Text(String::from("/")), Mods::default());
        assert!(by_key(&f.rt, input).focused, "the slash focuses {input}");
    }
    Ok(())
}

#[test]
fn the_search_bar_shows_the_slash_cap_only_outside_phones() -> Result<(), String>
{
    for (viewport, has_cap) in
        [((1280.0, 800.0), true), ((390.0, 844.0), false)]
    {
        let f = seed(1, no_save())?;
        let mut rt = runtime_at(f.rt.state, viewport);
        rt.frame(STEP);
        let shell = by_key(&rt, "decks-search");
        let cap = rt.elements().into_iter().any(|element| {
            element.role == "text"
                && element.text.as_deref() == Some("/")
                && contains(shell.rect, element.rect)
        });
        assert_eq!(cap, has_cap, "the slash cap at {viewport:?}");
    }
    Ok(())
}

#[test]
fn only_a_left_press_presses_a_control() -> Result<(), String> {
    // What a control paints is in the snap proof; this checks that the button
    // a press holds reaches the fill while the frame is built. The rail row
    // hovers in surface0 and presses in surface1.
    let mut f = seed(1, no_save())?;
    let colors = f.rt.state.colors();
    let (hover, press) = (colors.surface0, colors.surface1);
    assert_eq!(pointer::press_fill(hover, press), press, "a left press");

    // The rail opens no menu, so a right click must not press the row.
    let (x, y) = f.rt.find("nav-Browse").ok_or("no nav item")?;
    f.rt.pointer_move(x, y);
    f.rt.frame(STEP);
    f.rt.secondary_down(x, y);
    f.rt.frame(STEP);
    assert_eq!(
        pointer::press_fill(hover, press),
        hover,
        "a right click presses nothing"
    );
    assert_eq!(f.rt.state.view, View::Decks, "a right click navigates not");
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);

    f.rt.pointer_down(x, y);
    f.rt.frame(STEP);
    assert_eq!(
        pointer::press_fill(hover, press),
        press,
        "the next left press presses again"
    );
    f.rt.pointer_up(x, y);
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Browse, "the left press opened it");
    Ok(())
}

#[test]
fn a_button_inside_a_dialog_presses_with_the_left_button() -> Result<(), String>
{
    // A dialog is a modal, and Rune skips observers behind one: the buttons in
    // it have to record the press they take.
    let mut f = seed(1, no_save())?;
    let colors = f.rt.state.colors();
    let (hover, press) = (colors.surface0, colors.surface1);
    let deck = f.deck;
    click_key(&mut f.rt, &format!("decks-menu-{deck}-trigger"))?;
    click_label(&mut f.rt, "Remove")?;
    let (x, y) = f.rt.find("confirm-primary").ok_or("no dialog button")?;
    f.rt.pointer_move(x, y);
    f.rt.frame(STEP);
    f.rt.secondary_down(x, y);
    f.rt.frame(STEP);
    assert_eq!(
        pointer::press_fill(hover, press),
        hover,
        "a right click in a dialog presses nothing"
    );
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    f.rt.pointer_down(x, y);
    f.rt.frame(STEP);
    assert_eq!(
        pointer::press_fill(hover, press),
        press,
        "and its button presses with the left one"
    );
    Ok(())
}

#[test]
fn switching_screens_does_not_fade() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.set_system_reduced_motion(false);
    f.rt.key(KeyEvent {
        key: Key::Text("b".to_owned()),
        mods: Mods::default(),
    });
    f.rt.frame(0.0);

    assert_eq!(f.rt.state.view, View::Browse);
    let browse =
        f.rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("browse-search"))
            .ok_or("browse search did not mount")?;
    assert_eq!(browse.opacity, 1.0, "the new screen appears at once");
    assert!(
        f.rt.elements()
            .into_iter()
            .all(|element| element.key.as_deref() != Some("decks-search")),
        "the old screen leaves in the same frame"
    );
    Ok(())
}

fn progress_is_moving(
    setting: Option<bool>,
    system: bool,
) -> Result<bool, String> {
    let mut f = seed(4, no_save())?;
    f.rt.set_system_reduced_motion(system);
    f.rt.frame(0.0);
    f.rt.update(|state, _| state.options.reduce_motion = setting);
    f.rt.frame(0.0);
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    f.rt.key(KeyEvent {
        key: Key::Text("4".into()),
        mods: Mods::default(),
    });
    f.rt.frame(0.0);
    f.rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("review-progress-fill"))
        .map(|element| element.moving)
        .ok_or_else(|| "no progress fill".to_owned())
}

#[test]
fn reduce_motion_setting_controls_animation_for_the_whole_frame()
-> Result<(), String> {
    assert!(
        !progress_is_moving(Some(true), false)?,
        "Reduce overrides a full system"
    );
    assert!(
        progress_is_moving(Some(false), true)?,
        "Full overrides a reduced system"
    );
    assert!(!progress_is_moving(None, true)?, "System follows reduced");
    assert!(progress_is_moving(None, false)?, "System follows full");
    Ok(())
}

#[test]
fn reduced_motion_toast_needs_no_continuous_frames() -> Result<(), String> {
    let (_dir, mut reduced) = toast_runtime(true)?;
    let mut animating_frames = 0;
    for _ in 0..60 {
        animating_frames += usize::from(reduced.frame(1.0 / 60.0));
        assert!(
            reduced
                .elements()
                .iter()
                .any(|element| element.key.as_deref() == Some("toast-card-1")
                    && !element.exiting),
            "the toast stays visible while frames are counted"
        );
    }
    assert_eq!(
        animating_frames, 0,
        "a static countdown must not request animating frames"
    );

    let (_dir, mut normal) = toast_runtime(false)?;
    let animating_frames: usize =
        (0..10).map(|_| usize::from(normal.frame(1.0 / 60.0))).sum();
    assert_eq!(
        animating_frames, 10,
        "normal motion still animates the countdown"
    );
    Ok(())
}

/// Frames a settled window asks for. Animations off must need none of them.
fn moving_frames(rt: &mut Rt) -> usize {
    (0..12).filter(|_| rt.frame(1.0 / 60.0)).count()
}

/// A toast is the one overlay that arrives with motion of its own: the shell
/// lands an overlay's contents, and the stack asks for its cards' rise.
#[test]
fn a_toast_still_rises_with_animations_on() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    f.rt.set_system_reduced_motion(false);
    f.rt.update(|state, _| {
        state.toast(app::ToastKind::Success, "Saved");
    });
    f.rt.frame(1.0 / 60.0);
    assert!(
        by_key(&f.rt, "toast-stack").opacity < 1.0,
        "the toast fades in with animations on"
    );
    assert!(moving_frames(&mut f.rt) > 0, "its arrival still animates");
    Ok(())
}

#[test]
fn animations_off_leaves_no_frame_to_animate() -> Result<(), String> {
    let mut f = seed(4, no_save())?;
    f.rt.set_system_reduced_motion(false);
    f.rt.update(|state, _| state.options.reduce_motion = Some(true));
    f.rt.frame(STEP);
    assert_eq!(moving_frames(&mut f.rt), 0, "a settled screen holds still");

    // A screen switch.
    press(&mut f.rt, Key::Text("b".into()), Mods::default());
    assert_eq!(moving_frames(&mut f.rt), 0, "a screen switch lands at once");

    // A hover highlight on the rail.
    let (x, y) = f.rt.find("nav-Decks").ok_or("no nav item")?;
    f.rt.pointer_move(x, y);
    f.rt.frame(0.0);
    assert_eq!(moving_frames(&mut f.rt), 0, "a hover lands at once");

    // A press released off the button: the tint lands back at once.
    f.rt.pointer_down(x, y);
    f.rt.pointer_move(x, y + 300.0);
    f.rt.pointer_up(x, y + 300.0);
    f.rt.frame(0.0);
    assert_eq!(moving_frames(&mut f.rt), 0, "a release lands at once");

    // Study: the answer appears whole, and a grade moves the progress bar.
    start_review(&mut f);
    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(
        by_key(&f.rt, "review-answer").opacity,
        1.0,
        "the answer shows whole the frame it mounts"
    );
    assert_eq!(moving_frames(&mut f.rt), 0, "the answer lands at once");
    press(&mut f.rt, Key::Text("4".into()), Mods::default());
    assert_eq!(moving_frames(&mut f.rt), 0, "a grade lands at once");

    press(&mut f.rt, Key::Text(",".into()), Mods::default());
    click_label(&mut f.rt, "Typst")?;
    click_label(&mut f.rt, "LaTeX")?;
    assert_eq!(
        moving_frames(&mut f.rt),
        0,
        "a picked segment lands at once"
    );

    // Closing a deck folds its rows away.
    press(&mut f.rt, Key::Text("b".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::Browse, "b opens browse");
    expand_browse_decks(&mut f.rt)?;
    assert_eq!(moving_frames(&mut f.rt), 0, "opened decks land at once");
    click_key(&mut f.rt, "browse-group-Seeded")?;
    assert_eq!(moving_frames(&mut f.rt), 0, "a closing deck lands at once");

    // A kit text field: pointer feedback and focus land at once.
    press(&mut f.rt, Key::Text("a".into()), Mods::default());
    assert_eq!(moving_frames(&mut f.rt), 0, "the add screen lands at once");
    let field = by_key(&f.rt, "add-field-0").rect;
    let (x, y) = (field[0] + 40.0, field[1] + field[3] - 24.0);
    f.rt.pointer_move(x, y);
    f.rt.frame(0.0);
    assert_eq!(
        moving_frames(&mut f.rt),
        0,
        "a hover on a field lands at once"
    );
    f.rt.pointer_down(x, y);
    f.rt.pointer_up(x, y);
    f.rt.frame(0.0);
    assert_eq!(
        moving_frames(&mut f.rt),
        0,
        "focus on a field lands at once"
    );

    // A toast: its stack lands whole with its card, and its countdown holds.
    f.rt.update(|state, _| {
        state.toast(app::ToastKind::Success, "Saved");
    });
    f.rt.frame(1.0 / 60.0);
    for key in ["toast-stack", "toast-card-1"] {
        assert_eq!(
            by_key(&f.rt, key).opacity,
            1.0,
            "{key} lands whole with animations off"
        );
    }
    assert_eq!(moving_frames(&mut f.rt), 0, "a toast lands at once");

    Ok(())
}

#[test]
fn pressing_a_toast_anywhere_on_it_dismisses_it() -> Result<(), String> {
    // The tone icon, the message body, and the right end that held the close
    // button before the whole card dismissed.
    for across in [0.12, 0.5, 0.94] {
        let (_dir, mut rt) = toast_runtime(true)?;
        let rect = by_key(&rt, "toast-card-1").rect;
        let x = rect[0] + rect[2] * across;
        let y = rect[1] + rect[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(STEP);
        assert!(
            rt.state.toasts.is_empty(),
            "the message itself is the dismiss target at {across} across"
        );
    }
    Ok(())
}

#[test]
fn leaving_a_held_toast_credits_the_time_since_the_last_poll()
-> Result<(), String> {
    let (_dir, mut rt) = toast_runtime(true)?;
    let expires = rt
        .state
        .toasts
        .first()
        .map(|toast| toast.expires)
        .ok_or("no toast")?;
    // A hover that starts and ends between two polls.
    rt.update(|state, _| {
        state.hold_toast(1, 0.0);
        state.release_toast(1, 2.0);
    });
    let credited = rt
        .state
        .toasts
        .first()
        .map(|toast| toast.expires)
        .ok_or("no toast")?;
    assert!(
        (credited - expires - 2.0).abs() < 1e-9,
        "the two rested seconds are credited: {expires} then {credited}"
    );
    assert!(rt.state.toast_hold.is_none(), "the hold is released");
    Ok(())
}

#[test]
fn a_resting_pointer_holds_the_toast_countdown() -> Result<(), String> {
    let (_dir, mut rt) = toast_runtime(false)?;
    let expires = rt
        .state
        .toasts
        .first()
        .map(|toast| toast.expires)
        .ok_or("no toast")?;
    let bar = by_key(&rt, "toast-progress-1").rect[2];

    let (x, y) = rt.find("toast-card-1").ok_or("no toast card")?;
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.held_toasts(), 1, "the card the pointer rests on");

    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }
    let held = rt
        .state
        .toasts
        .first()
        .ok_or("a hovered message waits instead of expiring")?;
    let deadline = held.expires;
    assert!(
        deadline >= expires + 1.9,
        "two rested seconds slide the deadline: {expires} then {deadline}"
    );
    let width = by_key(&rt, "toast-progress-1").rect[2];
    assert!(
        (width - bar).abs() <= 3.0,
        "the bar keeps its remainder while held: {bar} then {width}"
    );

    rt.pointer_move(4.0, 4.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.held_toasts(), 0, "the pointer left the stack");
    let resumed = by_key(&rt, "toast-progress-1").rect[2];
    assert!(
        (resumed - bar).abs() <= 2.0,
        "the countdown resumes where it stopped: {bar} then {resumed}"
    );
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        !rt.state.toasts.is_empty(),
        "the message outlives the lifetime it was given before the hover"
    );
    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.state.toasts.is_empty(),
        "the message still retires once its extended deadline passes"
    );
    Ok(())
}

#[test]
fn a_held_toast_also_holds_the_older_cards_above_it() -> Result<(), String> {
    let (_dir, mut rt) = toast_runtime(true)?;
    rt.update(|state, _| {
        state.toast(app::ToastKind::Warning, "Older message");
    });
    rt.frame(STEP);

    let front = rt.find("toast-card-2").ok_or("no front card")?;
    rt.pointer_move(front.0, front.1);
    rt.frame(STEP);
    assert_eq!(
        rt.state.held_toasts(),
        2,
        "the front card holds the older card above it"
    );

    let top = rt.find("toast-card-1").ok_or("no top card")?;
    rt.pointer_move(top.0, top.1);
    rt.frame(STEP);
    assert_eq!(rt.state.held_toasts(), 1, "the top card holds only itself");
    Ok(())
}

#[test]
fn wheel_outside_screen_content_scrolls_the_page() -> Result<(), String> {
    let mut f = seed(100, no_save())?;
    for index in 0..100 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("Deck {index:04}"))
                .map_err(|error| error.to_string())?;
    }
    let state = f.rt.state;
    f.rt = runtime_at(state, (1600.0, 600.0));
    f.rt.state.options.paths.collection = f.dir.path().join("collection.anki2");
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });

    for (view, marker) in [
        (View::Decks, "decks-table"),
        (View::Browse, "browse-rows"),
        (View::AddCard, "add-header"),
        (View::Settings, "settings-study"),
        (View::Statistics, "stats-card-activity"),
    ] {
        f.rt.update(|state, tx| state.goto(view, tx));
        f.rt.frame(0.8);
        if view == View::Browse {
            expand_browse_decks(&mut f.rt)?;
        }
        let before = by_key(&f.rt, marker).rect[1];
        f.rt.wheel(1590.0, 300.0, -120.0);
        f.rt.frame(STEP);
        let after = by_key(&f.rt, marker).rect[1];
        assert!(
            after < before - 50.0,
            "{view:?} did not scroll from outside its content: {before} -> {after}"
        );
    }

    Ok(())
}

/// The status bar inset a 360x800 phone reports.
const STATUS_INSET: f32 = 24.0;
/// Layout snaps to a 1/64 pt grid, so an edge can land just under.
const EDGE_SLOP: f32 = 0.1;

/// The element with `prefix` in its key, skipping the ones named by `skip`.
fn first_keyed(rt: &Rt, prefix: &str, skip: &[&str]) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|element| {
        !element.exiting
            && element.key.as_deref().is_some_and(|key| {
                key.starts_with(prefix)
                    && !skip.iter().any(|part| key.contains(part))
            })
    })
}

#[test]
fn a_phone_keeps_every_screen_below_the_status_bar() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    f.rt.set_safe_area([STATUS_INSET, 0.0, 0.0, 0.0]);
    f.rt.frame(STEP);

    let cover = by_key(&f.rt, "system-bar-cover");
    assert_eq!(
        cover.rect,
        [0.0, 0.0, 390.0, STATUS_INSET],
        "the cover spans the status bar"
    );
    assert!(cover.inert, "the cover swallows no input");

    for (view, scroller) in [
        (View::Decks, "decks-scroll"),
        (View::Browse, "browse-table"),
        (View::AddCard, "add-scroll"),
        (View::Settings, "settings-scroll"),
        (View::Statistics, "statistics-scroll"),
    ] {
        f.rt.update(|state, tx| state.goto(view, tx));
        f.rt.frame(STEP);
        let page = by_key(&f.rt, scroller);
        assert!(
            page.rect[1] >= STATUS_INSET - EDGE_SLOP,
            "{view:?} starts under the status bar: {:?}",
            page.rect
        );
    }

    let before = by_key(&f.rt, "stats-card-activity").rect;
    f.rt.wheel(195.0, 400.0, -120.0);
    f.rt.frame(STEP);
    let after = by_key(&f.rt, "stats-card-activity").rect;
    assert!(
        after[1] < before[1],
        "the statistics page scrolls: {before:?} -> {after:?}"
    );
    assert_eq!(
        by_key(&f.rt, "system-bar-cover").rect,
        [0.0, 0.0, 390.0, STATUS_INSET],
        "the cover stays put while the page scrolls"
    );

    f.rt.set_safe_area([0.0; 4]);
    f.rt.frame(STEP);
    assert!(
        !f.rt.elements().iter().any(|element| {
            !element.exiting
                && element.key.as_deref() == Some("system-bar-cover")
        }),
        "a screen with no system bars has no cover"
    );

    Ok(())
}

#[test]
fn a_phone_keeps_the_study_screen_inside_its_bars() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    let state = f.rt.state;
    // The shortest phone the app opens at, where the stage has no slack to
    // spare: a height that counts the status bar pushes the controls down.
    f.rt = runtime_at(state, (360.0, 640.0));
    f.rt.set_safe_area([STATUS_INSET, 0.0, 0.0, 0.0]);
    f.rt.frame(STEP);
    start_review(&mut f);
    f.rt.frame(STEP);

    let top = by_key(&f.rt, "review-end").rect;
    assert!(
        top[1] >= STATUS_INSET - EDGE_SLOP,
        "the study top bar starts below the status bar: {top:?}"
    );
    let panel = first_keyed(&f.rt, "review-stage-", &["scroll", "content"])
        .map(|element| element.rect)
        .ok_or("the study stage is mounted")?;
    let footer =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("footer-"))
            })
            .map(|action| action.rect[1])
            .fold(640.0_f32, f32::min);
    let reveal = by_key(&f.rt, "review-reveal").rect;
    assert!(
        panel[1] >= STATUS_INSET - EDGE_SLOP,
        "study starts below the status bar: {panel:?}"
    );
    assert!(
        reveal[1] + reveal[3] <= footer + EDGE_SLOP,
        "the answer controls stay above the footer: {reveal:?} ends past {footer}"
    );

    Ok(())
}

#[test]
fn typing_a_query_writes_nothing() -> Result<(), String> {
    let (mut f, saves) = saving_seed(3)?;
    click_key(&mut f.rt, "decks-search")?;
    for ch in "abcde".chars() {
        press(&mut f.rt, Key::Text(ch.to_string()), Mods::default());
    }
    assert_eq!(f.rt.state.decks_ui.search.text, "abcde");
    f.rt.frame(SETTLED);
    assert_eq!(
        writes(&saves)?.len(),
        0,
        "a query belongs to the screen, not to the saved window state"
    );
    Ok(())
}

#[test]
fn a_launch_keeps_the_add_card_deck_until_the_form_opens() -> Result<(), String>
{
    let recorded: Saves = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&recorded);
    let saver: SettingsSaver = Arc::new(move |settings| {
        sink.lock()
            .map_err(|error| error.to_string())?
            .push(settings.clone());
        Ok(())
    });
    let (dir, store, deck, _) = create_collection(0)?;
    let mut options = Options::default();
    options.paths.collection = dir.path().join("collection.anki2");
    options.ui_state.add_card_deck = Some(deck);
    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: saver,
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    let mut rt = runtime_at(state, (1280.0, 800.0));
    for _ in 0..4 {
        rt.frame(0.2);
    }
    assert!(
        writes(&recorded)?.is_empty(),
        "a form that never opened must not clear the remembered deck"
    );
    Ok(())
}

#[test]
fn a_settings_change_still_writes_on_the_next_frame() -> Result<(), String> {
    let (mut f, saves) = saving_seed(1)?;
    f.rt.update(|state, _| state.options.theme = ThemeChoice::Light);
    f.rt.frame(STEP);

    let values = writes(&saves)?;
    assert_eq!(values.len(), 1, "a settings change is not deferred");
    assert_eq!(
        values.first().map(|settings| settings.theme),
        Some(ThemeChoice::Light)
    );
    Ok(())
}

#[test]
fn collapsing_the_rail_writes_its_width_once() -> Result<(), String> {
    let (mut f, saves) = saving_seed(0)?;
    let (x, y) = f.rt.find("nav-divider").ok_or("no nav divider")?;

    f.rt.pointer_down(x, y);
    f.rt.pointer_up(x, y);
    for _ in 0..10 {
        f.rt.frame(0.03);
    }

    let values = writes(&saves)?;
    assert_eq!(values.len(), 1, "the collapse settled into one write");
    assert_eq!(
        values
            .first()
            .and_then(|settings| settings.ui_state.nav_width),
        Some(theme::NAV_WIDTH_MIN),
        "the saved width is the one the collapse ends on"
    );
    Ok(())
}

#[test]
fn dragging_the_rail_divider_writes_the_final_width_once() -> Result<(), String>
{
    let (mut f, saves) = saving_seed(0)?;
    let (x, y) = f.rt.find("nav-divider").ok_or("no nav divider")?;
    let travel = [10.0_f32, 16.0, 22.0, 28.0, 34.0, 40.5];

    f.rt.pointer_down(x, y);
    for dx in travel {
        f.rt.pointer_move(x + dx, y);
        f.rt.frame(0.05);
    }
    let during = writes(&saves)?.len();
    assert!(
        during <= 1,
        "the drag wrote {during} times over {} moves",
        travel.len()
    );

    f.rt.pointer_up(x + 40.5, y);
    f.rt.frame(SETTLED);
    let values = writes(&saves)?;
    assert_eq!(values.len(), 1, "the drag settled into one write");
    let final_width = theme::NAV_WIDTH + 40.5;
    assert_eq!(f.rt.state.nav.width, Some(final_width));
    assert_eq!(
        values
            .first()
            .and_then(|settings| settings.ui_state.nav_width),
        Some(final_width.round()),
        "the saved width is the one the drag ended on, in whole points"
    );
    Ok(())
}

#[test]
fn launch_fills_one_stats_entry_per_deck() -> Result<(), String> {
    let (_dir, mut store, deck, _cards) = create_collection(1)?;
    let child = store
        .create_deck("Parent::Child")
        .map_err(|error| error.to_string())?;
    let state = State::launch(Launch {
        store: Box::new(store),
        options: Options::default(),
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });

    assert!(!state.decks_ui.stale, "the deck screen starts up to date");
    assert_eq!(
        state.decks_ui.stats.len(),
        state.decks.len(),
        "every cached deck needs its own stats entry"
    );
    let seeded = state
        .decks
        .iter()
        .position(|cached| cached.id == deck)
        .ok_or("the seeded deck is not cached")?;
    assert_eq!(
        state.decks_ui.stats.get(seeded).copied(),
        Some(DeckStats {
            new_cards: 1,
            total_cards: 1,
            ..DeckStats::default()
        }),
        "the seeded card counts as new for its own deck"
    );
    let nested = state
        .decks
        .iter()
        .position(|cached| cached.id == child.id)
        .ok_or("the child deck is not cached")?;
    assert_eq!(
        state.decks_ui.stats.get(nested).copied(),
        Some(DeckStats::default()),
        "the child deck holds no cards of its own"
    );
    assert_eq!(
        state.decks_ui.totals.new_cards, 1,
        "the summary counts the seeded card"
    );
    Ok(())
}

/// A finger is no pointer that hovers: it presses, so nothing lights up or opens
/// a tooltip under it. Dragging the page used to leave the control it started on
/// lit, with its tooltip following the scroll.
#[test]
fn a_finger_dragging_the_page_lights_no_hover_and_opens_no_tooltip()
-> Result<(), String> {
    let mut f = seed(6, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (1280.0, 800.0));
    f.rt.frame(STEP);
    f.rt.settle_all();
    let key = format!("decks-menu-{}-trigger", f.rt.state.decks[0].id);
    let (x, y) =
        f.rt.find(&key)
            .ok_or_else(|| "no deck actions button".to_owned())?;

    // The mouse hovers the glyph and explains it under the pointer.
    f.rt.pointer_move(x, y);
    for _ in 0..40 {
        f.rt.frame(1.0 / 60.0);
    }
    assert!(
        by_key(&f.rt, &key).hover > 0.9,
        "the mouse lights the button"
    );
    assert_eq!(
        f.rt.help_tooltip().map(|(words, _)| words.to_owned()),
        Some("Manage deck".to_owned()),
        "the mouse opens the tooltip"
    );
    f.rt.pointer_leave();
    for _ in 0..20 {
        f.rt.frame(1.0 / 60.0);
    }

    // The finger lands and drags the page: the press is the only look it
    // gets, and no tooltip.
    f.rt.touch(1, rune::TouchPhase::Started, x, y, 0.0);
    for _ in 0..5 {
        f.rt.frame(1.0 / 60.0);
    }
    assert!(
        by_key(&f.rt, &key).press > 0.0,
        "the finger presses the button it lands on"
    );
    assert_eq!(
        by_key(&f.rt, &key).hover,
        0.0,
        "a finger does not hover the button it lands on"
    );
    let (mut dy, mut at) = (0.0_f32, 0.05_f64);
    for step in 1..=20 {
        dy += 10.0;
        at += 1.0 / 60.0;
        f.rt.touch(1, rune::TouchPhase::Moved, x, y - dy, at);
        f.rt.frame(1.0 / 60.0);
        assert_eq!(
            by_key(&f.rt, &key).hover,
            0.0,
            "the dragged page keeps no hover lit at step {step}"
        );
        assert!(
            f.rt.help_tooltip().is_none(),
            "dragging opens no tooltip at step {step}"
        );
    }
    f.rt.touch(1, rune::TouchPhase::Ended, x, y - 200.0, 0.4);
    for _ in 0..20 {
        f.rt.frame(1.0 / 60.0);
    }
    assert_eq!(by_key(&f.rt, &key).hover, 0.0);
    assert!(f.rt.help_tooltip().is_none(), "lifting opens no tooltip");
    Ok(())
}

/// A finger that rests on a control explains it, on the control, and lifting
/// closes it. The tooltip is the control's own help, not one that follows the
/// finger.
#[test]
fn a_finger_resting_on_a_control_explains_it() -> Result<(), String> {
    let mut f = seed(6, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    f.rt.frame(STEP);
    f.rt.settle_all();
    start_review(&mut f);
    click_key(&mut f.rt, "review-reveal")?;
    f.rt.frame(STEP);

    // A grade sits outside every scroll view, and its hover look is the app's
    // own, so only the tooltip answers a finger.
    let rating =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("review-rating-"))
            })
            .ok_or("no grade to rest on")?;
    let key = rating.key.clone().unwrap_or_default();
    let button = rating.rect;
    let (x, y) = (button[0] + button[2] * 0.5, button[1] + button[3] * 0.5);
    f.rt.touch(1, rune::TouchPhase::Started, x, y, 0.0);
    for _ in 0..60 {
        f.rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        by_key(&f.rt, &key).hover,
        0.0,
        "a resting finger never lights the hover look"
    );
    let (words, rect) =
        f.rt.help_tooltip()
            .ok_or_else(|| "a resting finger explains the grade".to_owned())?;
    assert!(
        words.starts_with("Comes back in") || words == "Sends the card home.",
        "the grade says when the card returns: {words:?}"
    );
    assert!(
        rect[0] >= button[0] - 1.0
            && rect[0] + rect[2] <= button[0] + button[2] + 1.0,
        "the tooltip sits on the grade, not the fingertip: {rect:?} in {button:?}"
    );
    f.rt.touch(1, rune::TouchPhase::Ended, x, y, 1.0);
    for _ in 0..20 {
        f.rt.frame(1.0 / 60.0);
    }
    assert!(f.rt.help_tooltip().is_none(), "lifting closes it");
    Ok(())
}

/// A finger drops the pointer tooltip a mouse left open, so nothing a mouse
/// recorded reopens under the fingertip.
#[test]
fn a_finger_forgets_the_tooltip_a_mouse_left() -> Result<(), String> {
    let mut f = seed(6, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (1280.0, 800.0));
    f.rt.frame(STEP);
    f.rt.settle_all();
    let key = format!("decks-menu-{}-trigger", f.rt.state.decks[0].id);
    let button = by_key(&f.rt, &key).rect;
    let (_, y) =
        f.rt.find(&key)
            .ok_or_else(|| "no deck actions button".to_owned())?;
    let at = (button[0] + 8.0, y);
    f.rt.pointer_move(at.0, at.1);
    for _ in 0..40 {
        f.rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        f.rt.help_tooltip().map(|(words, _)| words.to_owned()),
        Some("Manage deck".to_owned()),
        "the mouse opens the tooltip"
    );
    // The finger lands on the same point, without the mouse leaving first.
    f.rt.touch(1, rune::TouchPhase::Started, at.0, at.1, 0.0);
    for _ in 0..10 {
        f.rt.frame(1.0 / 60.0);
    }
    let tip =
        f.rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("tip"))
            .ok_or_else(|| "no tip anchor".to_owned())?;
    assert_eq!(
        tip.help, None,
        "the finger clears the tooltip the mouse recorded"
    );
    Ok(())
}

/// A finger lights no segmented pill either: the pills paint their hover look
/// themselves, outside the shared interaction.
#[test]
fn a_finger_never_hovers_a_segmented_pill() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| state.goto(View::Settings, tx));
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    f.rt.frame(STEP);
    f.rt.settle_all();
    let (x, y) =
        f.rt.find("appearance-theme")
            .ok_or_else(|| "no theme control".to_owned())?;
    f.rt.touch(1, rune::TouchPhase::Started, x, y, 0.0);
    for _ in 0..10 {
        f.rt.frame(1.0 / 60.0);
    }
    let pills: Vec<(String, f32)> =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("segment"))
            })
            .map(|element| (element.key.unwrap_or_default(), element.hover))
            .collect();
    assert!(!pills.is_empty(), "the settings page shows its pills");
    assert!(
        pills.iter().all(|(_, hover)| *hover == 0.0),
        "a finger lights no pill: {pills:?}"
    );
    Ok(())
}

/// The first mouse move after a finger places the pointer tooltip under the
/// mouse. The move runs against the tree the finger built, before the next
/// build restores the rest, so its position must land then.
#[test]
fn the_first_mouse_move_after_a_finger_places_the_tooltip() -> Result<(), String>
{
    let mut f = seed(6, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (1280.0, 800.0));
    f.rt.frame(STEP);
    f.rt.settle_all();
    let (x, y) =
        f.rt.find("decks-import")
            .ok_or_else(|| "no Import button".to_owned())?;
    f.rt.touch(1, rune::TouchPhase::Started, x, y, 0.0);
    for _ in 0..5 {
        f.rt.frame(1.0 / 60.0);
    }
    f.rt.touch(1, rune::TouchPhase::Ended, x, y, 0.1);
    for _ in 0..5 {
        f.rt.frame(1.0 / 60.0);
    }
    let key = format!("decks-menu-{}-trigger", f.rt.state.decks[0].id);
    let actions = by_key(&f.rt, &key).rect;
    let at = (actions[0] + 12.0, actions[1] + actions[3] / 2.0);
    f.rt.pointer_move(at.0, at.1);
    for _ in 0..40 {
        f.rt.frame(1.0 / 60.0);
    }
    let (words, rect) =
        f.rt.help_tooltip()
            .ok_or_else(|| "the mouse explains the button".to_owned())?;
    assert_eq!(words, "Manage deck");
    let center = rect[0] + rect[2] / 2.0;
    assert!(
        (center - at.0).abs() < 2.0,
        "the tooltip sits under the pointer at {at:?}: {rect:?}"
    );
    Ok(())
}
