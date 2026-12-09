//! Writing the window's settings and remembered choices back to the file.

use std::mem;

use super::State;
use crate::Options;

/// How long a change that only touches the window's own state waits, so typing
/// and dragging cost one write instead of one per frame.
const UI_WRITE_DELAY: f64 = 0.5;

/// Slack for the frame clock reaching a deadline: a clock that steps exactly
/// onto one lands a rounding error short of it.
const CLOCK_SLACK: f64 = 1e-6;

impl State {
    /// Writes settings at once, and a window state change once it settles.
    ///
    /// Anything outside `ui_state` is written on the frame that sees it. A
    /// change that only touches `ui_state` records a deadline instead, and the
    /// returned deadline is the frame clock time the caller must wake at. A
    /// later change pushes that deadline out rather than dropping it: the write
    /// serialises the whole snapshot, so it covers everything that arrived.
    pub fn persist_if_changed(&mut self) -> Option<f64> {
        self.remember_window_state();
        let due = self
            .pending_ui_write
            .as_ref()
            .is_some_and(|(due, _)| self.clock + CLOCK_SLACK >= *due);
        if self.options == self.last_saved {
            self.pending_ui_write = None;
            self.save_failed = false;
            return None;
        }
        // A write that failed waits out its delay first: a config directory
        // that refuses the file would otherwise write, fail and report on every
        // frame of a drag, which is the frame's whole budget on a phone.
        if self.save_failed
            && let Some(at) = self.pending_ui_write.as_ref().map(|(at, _)| *at)
            && self.clock + CLOCK_SLACK < at
        {
            return Some(at);
        }
        if settings_changed(&mut self.options, &mut self.last_saved) || due {
            self.save_captured();
            // A write that failed armed its retry, and the caller has to wake
            // for it: settings wait to be saved even while nothing else redraws.
            return self.pending_ui_write.as_ref().map(|(due, _)| *due);
        }
        let seen = self
            .pending_ui_write
            .as_ref()
            .is_some_and(|(_, seen)| *seen == self.options.ui_state);
        if !seen {
            self.pending_ui_write = Some((
                self.clock + UI_WRITE_DELAY,
                self.options.ui_state.clone(),
            ));
        }
        self.pending_ui_write.as_ref().map(|(due, _)| *due)
    }

    /// Writes the current snapshot and remembers it as the saved baseline.
    pub fn save_now(&mut self) -> Result<(), String> {
        self.remember_window_state();
        self.write()
    }

    /// Writes the window's remembered choices immediately.
    pub fn persist_ui(&mut self) {
        self.remember_window_state();
        if self.options != self.last_saved {
            self.save_captured();
        }
    }

    /// Copies the choices the window holds itself into the saved snapshot.
    ///
    /// The Add Card deck lives in the form, so the snapshot reads it there
    /// instead of every place that sets it. A form that has not opened yet
    /// has no deck, and a launch keeps the saved one until it does.
    const fn remember_window_state(&mut self) {
        if let Some(deck) = self.add.deck_id {
            self.options.ui_state.add_card_deck = Some(deck);
        }
    }

    /// Writes the snapshot the caller just captured, reporting a failure the
    /// way `poll` does.
    ///
    /// A failed write leaves the deadline it overran in place, so retrying it
    /// on the next frame would write, fail and print again on every frame of a
    /// drag. The retry waits out [`UI_WRITE_DELAY`] instead, which still lands
    /// the snapshot as soon as the config directory allows it.
    fn save_captured(&mut self) {
        if let Err(error) = self.write() {
            eprintln!("ranki: cannot save settings: {error}");
            self.save_failed = true;
            self.pending_ui_write = Some((
                self.clock + UI_WRITE_DELAY,
                self.options.ui_state.clone(),
            ));
        }
    }

    /// Writes `options` and remembers it as the saved baseline.
    fn write(&mut self) -> Result<(), String> {
        (self.save_settings)(&self.options)?;
        self.last_saved.clone_from(&self.options);
        self.pending_ui_write = None;
        self.save_failed = false;
        Ok(())
    }
}

/// Whether anything outside `ui_state` differs from the last write.
///
/// Both snapshots move their window state aside, so the rest compares with the
/// derived `PartialEq` and no `Settings` clone.
fn settings_changed(live: &mut Options, saved: &mut Options) -> bool {
    let live_ui = mem::take(&mut live.ui_state);
    let saved_ui = mem::take(&mut saved.ui_state);
    let changed = *live != *saved;
    live.ui_state = live_ui;
    saved.ui_state = saved_ui;
    changed
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    use super::UI_WRITE_DELAY;
    use crate::SettingsSaver;
    use crate::app::{Launch, State};

    /// What the window's saver was asked for: writes taken, and whether it
    /// refuses the file.
    #[derive(Default)]
    struct Saver {
        writes: AtomicUsize,
        broken: Mutex<bool>,
    }

    /// What the saver answers: a refusal while it is broken, otherwise done.
    fn write(saver: &Saver) -> Result<(), String> {
        saver.writes.fetch_add(1, Ordering::SeqCst);
        let refuses = *saver.broken.lock().unwrap();
        if refuses {
            return Err(String::from("read-only file system"));
        }
        Ok(())
    }

    fn settings_saver(source: &Arc<Saver>) -> SettingsSaver {
        let counted = Arc::clone(source);
        Arc::new(move |_| write(&counted))
    }

    /// A launched window whose settings saver refuses the file until allowed.
    fn launched() -> (tempfile::TempDir, State, Arc<Saver>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.anki2");
        let store = ranki_storage::Collection::create(&path).unwrap();
        let saver = Arc::new(Saver {
            broken: Mutex::new(true),
            ..Saver::default()
        });
        let mut state = State::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: settings_saver(&saver),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        // A change outside the window state, so a write is owed at once.
        state.options.reduce_motion = Some(true);
        (dir, state, saver)
    }

    #[test]
    fn a_failed_settings_write_does_not_retry_on_every_frame() {
        let (_dir, mut state, saver) = launched();
        for frame in 0..60 {
            state.clock = f64::from(frame) / 60.0;
            state.persist_if_changed();
        }
        let writes = saver.writes.load(Ordering::SeqCst);
        assert!(
            writes <= 3,
            "a second of frames wrote {writes} times, at most two delays fit"
        );
    }

    #[test]
    fn a_settings_write_lands_once_the_file_can_be_written() {
        let (_dir, mut state, saver) = launched();
        state.persist_if_changed();
        assert_eq!(saver.writes.load(Ordering::SeqCst), 1, "the first write");
        *saver.broken.lock().unwrap() = false;
        state.clock += UI_WRITE_DELAY;
        state.persist_if_changed();
        assert_eq!(saver.writes.load(Ordering::SeqCst), 2, "the retry wrote");
        assert!(!state.save_failed, "the failure is cleared");
        state.clock += UI_WRITE_DELAY;
        state.persist_if_changed();
        assert_eq!(
            saver.writes.load(Ordering::SeqCst),
            2,
            "a saved snapshot is not written again"
        );
    }
}
