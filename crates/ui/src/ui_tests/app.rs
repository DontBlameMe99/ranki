//! App shell: navigation, shortcuts, screen transitions, motion and page
//! scrolling.

use super::{
    Fixture, Rt, STEP, by_key, click_key, create_collection,
    expand_browse_decks, no_save, press, runtime_at, seed, start_review,
};
use crate::{
    Options, SettingsSaver, ThemeChoice,
    app::{self, Launch, State, View},
    decks, nav, theme,
};
use ranki_model::{DeckStats, Store};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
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
        // Browse and Add focus their first field when they open, as the GPUI
        // window did, so the keys must arrive with nothing focused.
        f.rt.update(|_, tx| tx.blur());
        press(&mut f.rt, Key::Text(key.to_string()), Mods::default());
        assert_eq!(f.rt.state.view, view, "shortcut {key}");
    }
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

    // A picked setting segment changes its fill.
    press(&mut f.rt, Key::Text(",".into()), Mods::default());
    click_key(&mut f.rt, "appearance-motion-On")?;
    click_key(&mut f.rt, "appearance-motion-Off")?;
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
        (width - bar).abs() <= 1.0,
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

#[test]
fn typing_a_query_writes_the_window_state_once() -> Result<(), String> {
    let (mut f, saves) = saving_seed(3)?;
    click_key(&mut f.rt, "decks-search")?;

    let typed = "abcde";
    for ch in typed.chars() {
        press(&mut f.rt, Key::Text(ch.to_string()), Mods::default());
    }
    assert_eq!(f.rt.state.decks_ui.search.text, typed);

    let during = writes(&saves)?.len();
    assert_eq!(during, 0, "each keystroke wrote the window state");

    f.rt.frame(SETTLED);
    let values = writes(&saves)?;
    assert_eq!(values.len(), 1, "the typing settled into one write");
    assert_eq!(
        values
            .first()
            .map(|settings| settings.ui_state.deck_query.as_str()),
        Some(typed),
        "the whole query is in the single write"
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
fn dragging_the_rail_divider_writes_the_final_width_once() -> Result<(), String>
{
    let (mut f, saves) = saving_seed(0)?;
    let (x, y) = f.rt.find("nav-divider").ok_or("no nav divider")?;
    let travel = [10.0_f32, 16.0, 22.0, 28.0, 34.0, 40.0];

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

    f.rt.pointer_up(x + 40.0, y);
    f.rt.frame(SETTLED);
    let values = writes(&saves)?;
    assert_eq!(values.len(), 1, "the drag settled into one write");
    let final_width = theme::NAV_WIDTH + 40.0;
    assert_eq!(f.rt.state.nav.width, Some(final_width));
    assert_eq!(
        values
            .first()
            .and_then(|settings| settings.ui_state.nav_width),
        Some(final_width),
        "the saved width is the one the drag ended on"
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
