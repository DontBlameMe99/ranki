//! Retention card: what share of the reviews you actually remembered over the
//! chosen range, and young against mature cards.

use crate::components::Tip;
use rune::{Color, El, col, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Bordered, Palette, Rounding},
};

use super::aggregate::{Slice, Tally, state_help};
use super::{Range, State, card, dot_label, grouped, strong};
use crate::theme::Pad;
use crate::theme::Space;

/// Width one retention tile needs, since each names the window it covers.
const TILE_MIN_WIDTH: f32 = 200.0;

impl State {
    pub(super) fn retention(&self, state: &AppState, slice: &Slice) -> El {
        let colors = state.colors();
        let windows = [
            (
                "stats-retention-range",
                self.range.label(),
                slice.retention,
                colors.blue,
                window_help(self.range),
            ),
            (
                "stats-retention-young",
                "Young cards",
                slice.states[1].retention,
                colors.peach,
                state_help(1),
            ),
            (
                "stats-retention-mature",
                "Mature cards",
                slice.states[2].retention,
                colors.green,
                state_help(2),
            ),
        ];
        let tiles = row_of(
            windows.map(|(key, name, tally, hue, help)| {
                tile(key, name, tally, hue, colors).tip(help)
            }),
            TILE_MIN_WIDTH,
        );
        card(
            colors,
            "stats-card-retention",
            "Retention",
            Some(String::from("The share of reviews you remembered")),
            None,
        )
        .child(col().w_full().gap_by(Space::RELATED).child(tiles))
    }
}

/// What the range tile counts, in the words of the picker above it.
const fn window_help(range: Range) -> &'static str {
    match range {
        Range::Month => "Only the reviews of the last month count.",
        Range::Quarter => "Only the reviews of the last three months count.",
        Range::All => "Every review in the collection counts.",
    }
}

/// A row of tiles: they share the width and wrap when they no longer fit.
fn row_of(tiles: impl IntoIterator<Item = El>, min_width: f32) -> El {
    tiles
        .into_iter()
        .map(|tile| tile.grow(1.0).min_w(min_width))
        .fold(row().w_full().gap_by(Space::RELATED).flex_wrap(), El::child)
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
        .pad_x(Space::units(5))
        .pad_y(Space::BLOCK)
        .rounded(Rounding::Control)
        .fill(colors.mantle)
        .child(dot_label(hue, name, colors.subtext))
        .child(strong(value, 28.0, colors.text).margin_t(Space::GROUP))
        .child(
            text(format!("{} reviews", grouped(tally.total)))
                .font(theme::text_style(12.0, 400.0))
                .color(colors.overlay),
        )
}
