//! Tags screen: every tag in the collection, its note count, and the one
//! dialog that adds or renames a tag.
//!
//! A tag lives in the collection, not in this screen, so each write reads the
//! list back from the store and the rows never disagree with Browse or the
//! Add Card tag chips.

mod actions;
mod state;
mod view;

pub use self::{
    actions::{refresh, remove_tags, remove_unused},
    state::State,
};
