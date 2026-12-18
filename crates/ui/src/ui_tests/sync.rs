use super::{Rt, STEP, by_key, click_key, no_save, press, seed};
use crate::app::View;
use rune::{Cursor, Key, Mods};
use std::{
    sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[test]
fn enter_and_space_do_not_choose_a_copy() -> Result<(), String> {
    let mut fixture = seed(1, no_save())?;
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    fixture.rt.update(|state, _tx| {
        state.sync.set_signed_in(true);
        state.sync.conflict = Some(String::from("both copies changed"));
        state.sync.conflict_run = Arc::new(move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(ranki_sync::SyncedCollection {
                outcome: ranki_sync::SyncOutcome::Uploaded,
                media_usn: 0,
                staged: None,
            })
        });
        state.sync.media_run = Arc::new(|_, _, _| Ok(()));
    });
    fixture.rt.frame(STEP);
    let _button = by_key(&fixture.rt, "sync-use-ankivweb");
    press(&mut fixture.rt, Key::Enter, Mods::default());
    assert!(
        fixture.rt.state.sync.running.is_none(),
        "Enter started no resolution"
    );
    press(
        &mut fixture.rt,
        Key::Text(String::from(" ")),
        Mods::default(),
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0, "no copy was chosen");
    assert!(
        fixture.rt.state.sync.conflict.is_some(),
        "the conflict still waits"
    );
    Ok(())
}

#[test]
fn sync_now_is_inactive_with_default_cursor_while_syncing() -> Result<(), String>
{
    let mut fixture = seed(1, no_save())?;
    let gate = Arc::new(Barrier::new(2));
    let entered = Arc::clone(&gate);
    fixture.rt.update(|state, tx| {
        state.goto(View::Settings, tx);
        state.sync.set_initialized(true);
        state.sync.set_signed_in(true);
        state.sync.set_auto_disabled(false);
        state.sync.sync_run = Arc::new(move |_| {
            entered.wait();
            Ok(ranki_sync::SyncedCollection {
                outcome: ranki_sync::SyncOutcome::NoChanges,
                media_usn: 0,
                staged: None,
            })
        });
        state.sync.media_run = Arc::new(|_, _, _| Ok(()));
    });
    fixture.rt.frame(STEP);
    scroll_to(&mut fixture.rt, "sync-now")?;

    let idle = by_key(&fixture.rt, "sync-now");
    assert!(idle.focusable, "Sync now takes focus while idle");
    let (x, y) = fixture
        .rt
        .find("sync-now")
        .ok_or_else(|| String::from("no sync-now button"))?;
    fixture.rt.pointer_move(x, y);
    assert_eq!(fixture.rt.cursor(), Cursor::Pointer, "idle cursor points");

    click_key(&mut fixture.rt, "sync-now")?;
    fixture.rt.frame(0.05);
    assert!(fixture.rt.state.sync.busy(), "the click started a sync");

    let busy = by_key(&fixture.rt, "sync-now");
    assert!(!busy.focusable, "busy Sync now is disabled");
    let (x, y) = fixture
        .rt
        .find("sync-now")
        .ok_or_else(|| String::from("no sync-now button"))?;
    fixture.rt.pointer_move(x, y);
    assert_eq!(
        fixture.rt.cursor(),
        Cursor::Default,
        "busy Sync now shows an inactive cursor"
    );

    gate.wait();
    let deadline = Instant::now() + Duration::from_secs(2);
    while fixture.rt.state.sync.busy() && Instant::now() < deadline {
        fixture.rt.frame(0.05);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!fixture.rt.state.sync.busy(), "the sync finished");
    Ok(())
}

fn scroll_to(rt: &mut Rt, key: &str) -> Result<(), String> {
    let bottom = rt.state.height - 48.0;
    for _ in 0..40 {
        let (_, y) = rt
            .find(key)
            .ok_or_else(|| format!("no element with key {key}"))?;
        if y > 64.0 && y < bottom {
            return Ok(());
        }
        let dy = if y >= bottom { -140.0 } else { 140.0 };
        rt.wheel(rt.state.width * 0.5, rt.state.height * 0.5, dy);
        rt.frame(0.05);
    }
    Err(format!("{key} never scrolled into view"))
}
