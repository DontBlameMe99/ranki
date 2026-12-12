//! Deck list screen: deck dialogs, header, summary, rows and the
//! virtualized table.

use super::{click_key, click_label, no_save, placed, press, seed, text};
use crate::app::Confirmation;
use std::{
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use crate::sync::seed_signed_in_for_scene;
use rune::{Key, Mods, TouchPhase};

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
type SyncCalls = Arc<Mutex<u32>>;

/// A phone or desktop window signed in to `AnkiWeb` with sync on, whose sync
/// runner counts calls instead of reaching the network.
fn pull_seed(
    viewport: (f32, f32),
    reduced_motion: bool,
) -> Result<(super::Fixture, SyncCalls), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = dir.path().join("collection.anki2");
    let store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let mut options = super::Options::default();
    options.paths.collection = path;
    options.sync.enabled = true;
    options.sync.auto = false;
    if reduced_motion {
        options.reduce_motion = Some(true);
    }
    let mut state = super::State::launch(super::Launch {
        store: Box::new(store),
        options,
        save_settings: super::no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    seed_signed_in_for_scene(&mut state);
    let calls = Arc::new(Mutex::new(0_u32));
    let counter = Arc::clone(&calls);
    state.sync.sync_run = Arc::new(move |_, _, _, _, _| {
        let mut guard = counter.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = guard.saturating_add(1);
        Ok(ranki_sync::SyncedCollection {
            outcome: ranki_sync::SyncOutcome::NoChanges,
            media_usn: 0,
            staged: None,
        })
    });
    state.sync.media_run = Arc::new(|_, _, _, _, _, _, _| Ok(()));
    let mut rt = super::runtime_at(state, viewport);
    // The reported window size lands after the first layout, so the mobile
    // gate reads it from the second frame on.
    rt.frame(0.05);
    rt.frame(0.05);
    Ok((
        super::Fixture {
            dir,
            rt,
            deck: 1,
            cards: Vec::new(),
        },
        calls,
    ))
}

fn sync_calls(calls: &SyncCalls) -> u32 {
    calls
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .to_owned()
}

/// Waits up to two seconds for the spawned sync to reach its runner.
fn await_sync_calls(calls: &SyncCalls) -> u32 {
    let timeout = Duration::from_secs(2);
    let started = Instant::now();
    while started.elapsed() < timeout && sync_calls(calls) == 0 {
        thread::sleep(Duration::from_millis(10));
    }
    sync_calls(calls)
}

/// Drags a finger down the decks page from `start` and lets go, in ten steps.
fn pull_drag(rt: &mut super::Rt, start: (f32, f32), travel: f32) {
    let mut t = 0.0_f64;
    rt.touch(1, TouchPhase::Started, start.0, start.1, t);
    rt.frame(0.05);
    for frac in [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0] {
        t += 0.05;
        rt.touch(1, TouchPhase::Moved, start.0, start.1 + travel * frac, t);
        rt.frame(0.05);
    }
    t += 0.05;
    rt.touch(1, TouchPhase::Ended, start.0, start.1 + travel, t);
    for _ in 0..12 {
        rt.frame(0.05);
    }
}

/// Drags a finger down the decks page, back up shallow, and lets go.
fn pull_drag_back(rt: &mut super::Rt, start: (f32, f32)) {
    let mut t = 0.0_f64;
    rt.touch(1, TouchPhase::Started, start.0, start.1, t);
    rt.frame(0.05);
    for frac in [
        30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0, 270.0, 300.0,
    ] {
        t += 0.05;
        rt.touch(1, TouchPhase::Moved, start.0, start.1 + frac, t);
        rt.frame(0.05);
    }
    for frac in [270.0, 240.0, 210.0, 180.0, 150.0, 120.0] {
        t += 0.05;
        rt.touch(1, TouchPhase::Moved, start.0, start.1 + frac, t);
        rt.frame(0.05);
    }
    t += 0.05;
    rt.touch(1, TouchPhase::Ended, start.0, start.1 + 120.0, t);
    for _ in 0..12 {
        rt.frame(0.05);
    }
}

#[test]
fn releasing_a_phone_pull_past_the_depth_syncs() -> Result<(), String> {
    let (mut f, calls) = pull_seed((390.0, 844.0), false)?;
    assert!(f.rt.find("decks-pull").is_some());
    pull_drag(&mut f.rt, (195.0, 480.0), 300.0);
    assert_eq!(await_sync_calls(&calls), 1);
    Ok(())
}

#[test]
fn pulling_while_an_import_runs_does_not_sync() -> Result<(), String> {
    let (mut f, calls) = pull_seed((390.0, 844.0), false)?;
    f.rt.state.import_running = true;
    pull_drag(&mut f.rt, (195.0, 480.0), 300.0);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(sync_calls(&calls), 0);
    Ok(())
}

#[test]
fn dragging_back_below_the_depth_before_releasing_does_not_sync()
-> Result<(), String> {
    let (mut f, calls) = pull_seed((390.0, 844.0), false)?;
    pull_drag_back(&mut f.rt, (195.0, 480.0));
    thread::sleep(Duration::from_millis(200));
    assert_eq!(sync_calls(&calls), 0);
    Ok(())
}

#[test]
fn releasing_a_shallow_phone_pull_does_not_sync() -> Result<(), String> {
    let (mut f, calls) = pull_seed((390.0, 844.0), false)?;
    pull_drag(&mut f.rt, (195.0, 480.0), 120.0);
    for _ in 0..12 {
        f.rt.frame(0.05);
    }
    thread::sleep(Duration::from_millis(200));
    assert_eq!(sync_calls(&calls), 0);
    Ok(())
}

#[test]
fn pulling_on_desktop_does_not_sync() -> Result<(), String> {
    let (mut f, calls) = pull_seed((1280.0, 800.0), false)?;
    assert!(f.rt.find("decks-pull").is_none());
    pull_drag(&mut f.rt, (640.0, 400.0), 300.0);
    for _ in 0..12 {
        f.rt.frame(0.05);
    }
    thread::sleep(Duration::from_millis(200));
    assert_eq!(sync_calls(&calls), 0);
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
fn cursor_at(rt: &mut super::Rt, point: (f32, f32)) -> rune::Cursor {
    rt.pointer_move(point.0, point.1);
    rt.frame(0.0);
    rt.cursor()
}

fn dialog_rect(rt: &super::Rt) -> Result<[f32; 4], String> {
    rt.elements()
        .into_iter()
        .find(|element| element.role == "dialog" && !element.exiting)
        .map(|element| element.rect)
        .ok_or_else(|| "no dialog".to_string())
}
#[test]
fn kit_dialogs_show_the_hand_only_on_controls() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "decks-create-button")?;
    f.rt.frame(0.5);

    let dialog = dialog_rect(&f.rt)?;
    // Padding, title, and the gaps between controls are not controls: arrow.
    for (label, point) in [
        ("panel corner", (dialog[0] + 2.0, dialog[1] + 2.0)),
        ("title", (dialog[0] + 24.0, dialog[1] + 16.0)),
        (
            "left padding",
            (dialog[0] + 3.0, dialog[1] + dialog[3] * 0.5),
        ),
        ("scrim", (15.0, 15.0)),
    ] {
        assert_eq!(
            cursor_at(&mut f.rt, point),
            rune::Cursor::Default,
            "{label}"
        );
    }
    // The name field reads as text, and the submit button as the hand.
    let field = f
        .rt
        .elements()
        .into_iter()
        .find(|element| {
            element.label.as_deref() == Some("Deck name") && !element.exiting
        })
        .ok_or("no name field")?;
    assert_eq!(
        cursor_at(
            &mut f.rt,
            (field.rect[0] + 4.0, field.rect[1] + field.rect[3] * 0.5)
        ),
        rune::Cursor::Text,
        "name field"
    );
    let submit = f.rt.find("decks-create-submit").ok_or("no submit button")?;
    assert_eq!(
        cursor_at(&mut f.rt, submit),
        rune::Cursor::Pointer,
        "submit button"
    );
    // An empty press in the body keeps the field focused, as the kit shield did.
    click_label(&mut f.rt, "Deck name")?;
    text(&mut f.rt, "A");
    let (x, y) = (dialog[0] + 3.0, dialog[1] + dialog[3] * 0.5);
    f.rt.pointer_down(x, y);
    f.rt.pointer_up(x, y);
    f.rt.frame(0.05);
    text(&mut f.rt, "B");
    assert_eq!(f.rt.state.decks_ui.create_edit.text, "AB");
    press(&mut f.rt, Key::Escape, Mods::default());
    f.rt.frame(0.5);

    // The confirmation dialog is a second kit dialog: same arrow on its panel.
    let deck_id =
        f.rt.state
            .decks
            .first()
            .map(|deck| deck.id)
            .ok_or("no deck")?;
    f.rt.update(|state, _tx| {
        state.confirmation = Some(Confirmation::RemoveDeck {
            id: deck_id,
            name: "X".to_string(),
        });
    });
    f.rt.frame(0.5);
    f.rt.find("confirm-primary").ok_or("no confirm button")?;
    let dialog = dialog_rect(&f.rt)?;
    assert_eq!(
        cursor_at(&mut f.rt, (dialog[0] + 3.0, dialog[1] + dialog[3] * 0.5)),
        rune::Cursor::Default,
        "confirmation panel"
    );
    Ok(())
}

#[test]
fn releasing_a_phone_pull_with_reduced_motion_still_syncs() -> Result<(), String>
{
    let (mut f, calls) = pull_seed((390.0, 844.0), true)?;
    pull_drag(&mut f.rt, (195.0, 480.0), 300.0);
    assert_eq!(await_sync_calls(&calls), 1);
    Ok(())
}

#[test]
fn releasing_a_mouse_pull_past_the_depth_syncs() -> Result<(), String> {
    let (mut f, calls) = pull_seed((390.0, 844.0), false)?;
    f.rt.pointer_down(195.0, 480.0);
    f.rt.frame(0.05);
    for frac in [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0] {
        f.rt.pointer_move(195.0, 480.0 + 300.0 * frac);
        f.rt.frame(0.05);
    }
    f.rt.pointer_up(195.0, 780.0);
    for _ in 0..12 {
        f.rt.frame(0.05);
    }
    assert_eq!(await_sync_calls(&calls), 1);
    Ok(())
}
