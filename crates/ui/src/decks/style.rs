//! Deck screen colors, name hues, and the local clock helper.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    app::State as AppState,
    theme::{self, Style},
};

pub(super) fn state_colors(state: &AppState) -> Style {
    Style::new(state.colors(), state.theme())
}

pub(super) fn contains_lowercase(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_lowercase().contains(needle_lower)
}

pub(super) fn unix_now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(i64::MAX)
}

pub(super) fn deck_hue(path: &str, colors: theme::Palette) -> rune::Color {
    let fingerprint = path
        .bytes()
        .fold(0usize, |sum, byte| sum.wrapping_add(usize::from(byte)));
    match fingerprint % 3 {
        0 => colors.mauve,
        1 => colors.teal,
        _ => colors.peach,
    }
}
