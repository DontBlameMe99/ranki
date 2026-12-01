//! Writing the window's settings and remembered choices back to the file.

use std::mem;

use super::State;
use crate::{Options, persist};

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
        self.options.ui_state = persist::capture(self);
        let due = self
            .pending_ui_write
            .as_ref()
            .is_some_and(|(due, _)| self.clock + CLOCK_SLACK >= *due);
        if self.options == self.last_saved {
            self.pending_ui_write = None;
            return None;
        }
        if settings_changed(&mut self.options, &mut self.last_saved) || due {
            self.save_captured();
            return None;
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
        self.options.ui_state = persist::capture(self);
        self.write()
    }

    /// Writes the window's remembered choices immediately.
    pub fn persist_ui(&mut self) {
        self.options.ui_state = persist::capture(self);
        if self.options != self.last_saved {
            self.save_captured();
        }
    }

    /// Writes the snapshot the caller just captured, reporting a failure the
    /// way `poll` does.
    fn save_captured(&mut self) {
        if let Err(error) = self.write() {
            eprintln!("ranki: cannot save settings: {error}");
        }
    }

    /// Writes `options` and remembers it as the saved baseline.
    fn write(&mut self) -> Result<(), String> {
        (self.save_settings)(&self.options)?;
        self.last_saved.clone_from(&self.options);
        self.pending_ui_write = None;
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
