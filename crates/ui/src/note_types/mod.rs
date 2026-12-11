//! Note types screen: the type list and the editor for its fields, cards, and
//! styling.
//!
//! The editor works on a draft the store never sees until Save, so a switch to
//! another type drops the edit without a prompt.

mod actions;
mod state;
mod view;

pub use self::{
    actions::{
        open_menu, refresh, refresh_after_write, remove_note_types,
        remove_unused,
    },
    state::{Draft, State},
};
