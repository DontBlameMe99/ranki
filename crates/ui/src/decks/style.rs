//! Deck screen colors and the local clock helper.

use crate::{app::State as AppState, theme::Style};

pub(super) fn state_colors(state: &AppState) -> Style {
    Style::new(state.colors(), state.theme())
}

pub(super) fn contains_lowercase(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_lowercase().contains(needle_lower)
}

pub use crate::app::now_secs as unix_now;
