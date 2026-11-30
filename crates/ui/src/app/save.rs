//! Writing the window's settings and remembered choices back to the file.

use super::State;
use crate::persist;

impl State {
    /// Writes settings and UI state that changed since the last save.
    pub fn persist_if_changed(&mut self) {
        self.options.ui_state = persist::capture(self);
        if self.options == self.last_saved {
            return;
        }
        if let Err(error) = self.save_now() {
            eprintln!("ranki: cannot save settings: {error}");
        }
    }

    /// Writes the current snapshot and remembers it as the saved baseline.
    pub fn save_now(&mut self) -> Result<(), String> {
        self.options.ui_state = persist::capture(self);
        (self.save_settings)(&self.options)?;
        self.last_saved = self.options.clone();
        Ok(())
    }

    /// Writes the window's remembered choices immediately.
    pub fn persist_ui(&mut self) {
        self.persist_if_changed();
    }
}
