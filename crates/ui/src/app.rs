//! Root state, screen routing, keyboard handling, and the app shell.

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
pub use collection::{note_collection_change, request_reload};
pub use dispatch::dispatch;
#[cfg(feature = "frame-hud")]
pub use hud::Hud;
pub use keymap::{Action, display as display_key};
pub use keys::{on_key, set_aside_for_key};
pub use poll::poll;
pub use press::{RowHit, on_row};
pub use scenes::SCENES;
pub use shell::{setup, view};
pub use startup::{
    StartupLoad, poll as poll_startup_load, start as start_startup_load,
};
pub use state::{Launch, PendingScene, SchedulerUpdate, State, View};
pub use toast::{
    EXTERNAL_CHANGE_MESSAGE, MAX_TOASTS, TOAST_LIFETIME, Toast, ToastHold,
    ToastKind,
};
