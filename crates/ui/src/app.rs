mod action;
mod collection;
mod dispatch;
#[cfg(feature = "frame-hud")]
pub mod hud;
pub mod keymap;
mod keys;
mod poll;
mod press;
mod save;
mod scenes;
mod shell;
mod startup;
mod state;
mod toast;

pub use action::{Confirmation, SetAside, UiAction};
pub use collection::note_collection_change;
pub use dispatch::dispatch;
#[cfg(feature = "frame-hud")]
pub use hud::Hud;
pub use keymap::{Action, display as display_key};
pub use keys::{on_key, set_aside_for_key};
pub use poll::poll;
pub use press::{DeckRowHit, RowHit, TablePress, on_deck_row, on_row};
pub use scenes::SCENES;
pub use shell::{setup, view};
pub use startup::{
    StartupLoad, poll as poll_startup_load, start as start_startup_load,
};
pub use state::{SchedulerUpdate, Startup, State, View};
pub use toast::{MAX_TOASTS, TOAST_LIFETIME, Toast, ToastKind};

#[must_use]
pub fn now_secs() -> i64 {
    match ranki_model::now_secs() {
        Ok(seconds) => seconds,
        Err(ranki_model::ClockError::BeforeEpoch(_)) => 0,
        Err(ranki_model::ClockError::OutOfRange) => i64::MAX,
    }
}
