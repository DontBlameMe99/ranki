//! Retention card: what share of the reviews you actually remembered, over the
//! last week and month, and young against mature cards.

use rune::{Color, El, col, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Palette},
};

use super::aggregate::{STATE_NAMES, Slice, Tally};
use super::{State, card, dot_label, grouped, strong};

/// Width at which the retention tiles stop fitting side by side.
const TILE_MIN_WIDTH: f32 = 130.0;
/// Width the state tiles need, since each one names the window it covers.
const STATE_TILE_MIN_WIDTH: f32 = 200.0;

impl State {
    pub(super) fn retention(&self, state: &AppState, slice: &Slice) -> El {
        let colors = state.colors();
        let windows = [
            (
                "stats-retention-week",
                "Last 7 days",
                self.stats.retention_week,
                colors.blue,
            ),
            (
                "stats-retention-month",
                "Last 30 days",
                self.stats.retention_month,
                colors.teal,
            ),
            (
                "stats-retention-all",
                "All time",
                self.stats.retention_all,
                colors.mauve,
            ),
        ];
        let tiles = row_of(
            windows.map(|(key, name, tally, hue)| {
                tile(key, name, tally, hue, colors)
            }),
            TILE_MIN_WIDTH,
        );
        let learned = row_of(
            [
                (1, "stats-retention-young", colors.peach),
                (2, "stats-retention-mature", colors.green),
            ]
            .into_iter()
            .filter_map(|(index, key, hue)| {
                let answers = slice.states.get(index)?;
                let name = STATE_NAMES.get(index)?;
                Some(tile(
                    key,
                    &format!("{name} cards, {}", self.range.label()),
                    answers.retention,
                    hue,
                    colors,
                ))
            }),
            STATE_TILE_MIN_WIDTH,
        );
        card(
            colors,
            "stats-card-retention",
            "Retention",
            Some(String::from("The share of reviews you remembered")),
            None,
        )
        .child(
            col().w_full().gap(12.0).child(tiles).child(learned).child(
                dot_label(
                    colors.overlay,
                    "Learning steps are not counted as reviews",
                    colors.subtext,
                ),
            ),
        )
    }
}

/// A row of tiles: they share the width and wrap when they no longer fit.
fn row_of(tiles: impl IntoIterator<Item = El>, min_width: f32) -> El {
    tiles
        .into_iter()
        .map(|tile| tile.grow(1.0).min_w(min_width))
        .fold(row().w_full().gap(12.0).flex_wrap(), El::child)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a tile carries its key, name, tally, and ink"
)]
fn tile(
    key: &'static str,
    name: &str,
    tally: Tally,
    hue: Color,
    colors: Palette,
) -> El {
    let value = tally.percent().map_or_else(
        || String::from("\u{2013}"),
        |percent| format!("{percent}%"),
    );
    col()
        .key(key)
        .px(20.0)
        .py(16.0)
        .radius(14.0)
        .fill(colors.mantle)
        .child(dot_label(hue, name, colors.subtext))
        .child(strong(value, 28.0, colors.text).mt(6.0))
        .child(
            text(format!("{} reviews", grouped(tally.total)))
                .font(theme::text_style(12.0, 400.0))
                .color(colors.overlay),
        )
}
