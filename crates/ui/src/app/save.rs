use std::mem;

use super::{State, ToastKind};
use crate::Options;

const UI_WRITE_DELAY: f64 = 0.5;

const CLOCK_SLACK: f64 = 1e-6;

impl State {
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
        if self.save_failed
            && let Some(at) = self.pending_ui_write.as_ref().map(|(at, _)| *at)
            && self.clock + CLOCK_SLACK < at
        {
            return Some(at);
        }
        if settings_changed(&mut self.options, &mut self.last_saved) || due {
            self.save_captured();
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

    pub fn save_now(&mut self) -> Result<(), String> {
        self.remember_window_state();
        self.write()
    }

    pub fn persist_ui(&mut self) {
        self.remember_window_state();
        if self.options != self.last_saved {
            self.save_captured();
        }
    }

    const fn remember_window_state(&mut self) {
        if let Some(deck) = self.add.deck_id {
            self.options.ui_state.add_card_deck = Some(deck);
        }
    }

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
    pub fn save_toast(&mut self, prefix: &str) {
        let Err(error) = self.save_now() else {
            return;
        };
        let text = if prefix.is_empty() {
            error
        } else {
            format!("{prefix}: {error}")
        };
        self.toast(ToastKind::Error, text);
    }

    fn write(&mut self) -> Result<(), String> {
        (self.save_settings)(&self.options)?;
        self.last_saved.clone_from(&self.options);
        self.pending_ui_write = None;
        self.save_failed = false;
        Ok(())
    }
}

fn settings_changed(live: &mut Options, saved: &mut Options) -> bool {
    let live_ui = mem::take(&mut live.ui_state);
    let saved_ui = mem::take(&mut saved.ui_state);
    let changed = *live != *saved;
    live.ui_state = live_ui;
    saved.ui_state = saved_ui;
    changed
}
