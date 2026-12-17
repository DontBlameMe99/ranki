use crate::components::Tip;
use rune::{Color, El, col, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Bordered, Palette, Rounding},
};

use super::aggregate::{Slice, Tally, state_help};
use super::{Range, StatCard, State, card, dot_label, grouped, strong};
use crate::theme::Pad;
use crate::theme::Space;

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
                RetentionTile {
                    key,
                    name,
                    tally,
                    hue,
                    colors,
                }
                .build()
                .tip(help)
            }),
            TILE_MIN_WIDTH,
        );
        card(
            colors,
            StatCard {
                key: "stats-card-retention",
                title: "Retention",
                subtitle: Some(String::from(
                    "The share of reviews you remembered",
                )),
                side: None,
            },
        )
        .child(col().w_full().gap_by(Space::RELATED).child(tiles))
    }
}

const fn window_help(range: Range) -> &'static str {
    match range {
        Range::Month => "Only the reviews of the last month count.",
        Range::Quarter => "Only the reviews of the last three months count.",
        Range::All => "Every review in the collection counts.",
    }
}

fn row_of(tiles: impl IntoIterator<Item = El>, min_width: f32) -> El {
    tiles
        .into_iter()
        .map(|tile| tile.grow(1.0).min_w(min_width))
        .fold(row().w_full().gap_by(Space::RELATED).flex_wrap(), El::child)
}

struct RetentionTile<'a> {
    key: &'static str,
    name: &'a str,
    tally: Tally,
    hue: Color,
    colors: Palette,
}

impl RetentionTile<'_> {
    fn build(self) -> El {
        let key = self.key;
        let name = self.name;
        let tally = self.tally;
        let hue = self.hue;
        let colors = self.colors;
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
}
