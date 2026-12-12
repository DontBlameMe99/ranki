//! The sync conflict modal: keyboard focus must not choose a copy by itself.

use super::{STEP, by_key, no_save, press, seed};
use rune::{Key, Mods};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn enter_and_space_do_not_choose_a_copy() -> Result<(), String> {
    let mut fixture = seed(1, no_save())?;
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    fixture.rt.update(|state, _tx| {
        state.sync.signed_in = true;
        state.sync.conflict = Some(String::from("both copies changed"));
        state.sync.conflict_run = Arc::new(move |_, _, _, _, _, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(ranki_sync::SyncedCollection {
                outcome: ranki_sync::SyncOutcome::Uploaded,
                media_usn: 0,
                staged: None,
            })
        });
        state.sync.media_run = Arc::new(|_, _, _, _, _, _, _, _| Ok(()));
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
