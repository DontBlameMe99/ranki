#[cfg(feature = "frame-hud")]
pub mod hud;
mod keys;
mod poll;
mod scenes;
mod shell;

use crate::keymap;
pub use crate::keymap::{Action, display as display_key, set_aside_for_key};
pub use crate::{
    Confirmation, DeckRowHit, RowHit, SetAside, Startup, State, TOAST_LIFETIME,
    TablePress, Toast, ToastKind, UiAction, View, dispatch,
    note_collection_change, now_secs, on_deck_row, on_row,
    poll as poll_startup_load, start as start_startup_load,
};
#[cfg(feature = "frame-hud")]
pub use hud::Hud;
pub use keys::on_key;
pub use poll::poll;
pub use scenes::SCENES;
pub use shell::{setup, view};
