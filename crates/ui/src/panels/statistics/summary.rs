use crate::components::Tip;
use rune::{El, col, el};

use crate::theme::{Bordered, Palette, Rounding};

use super::{StatCard, State, card, dot_label, strong};
use crate::theme::Pad;
use crate::theme::Space;

const TILE_MIN_WIDTH: f32 = 180.0;

impl State {
    pub(super) fn card_counts(&self, colors: Palette) -> El {
        let totals = &self.totals;
        let counts = [
            (
                "New",
                totals.new_cards,
                colors.blue,
                "stats-tile-new",
                "Cards you have not answered yet.",
            ),
            (
                "Learning",
                totals.learning_cards,
                colors.red,
                "stats-tile-learning",
                "Cards still in their learning steps, back within minutes.",
            ),
            (
                "Review",
                totals.review_cards,
                colors.green,
                "stats-tile-review",
                "Cards that finished learning, due again in days or months.",
            ),
            (
                "Total",
                totals.total_cards,
                colors.mauve,
                "stats-tile-total",
                "Every card in the collection.",
            ),
        ];
        let mut tiles = el()
            .w_full()
            .auto_fit_columns(TILE_MIN_WIDTH)
            .gap_by(Space::BLOCK);
        for (name, value, hue, key, help) in counts {
            tiles = tiles.child(
                col()
                    .key(key)
                    .pad_x(Space::units(5))
                    .pad_y(Space::BLOCK)
                    .rounded(Rounding::Control)
                    .fill(colors.mantle)
                    .tip(help)
                    .child(dot_label(hue, name, colors.subtext))
                    .child(
                        strong(value.to_string(), 28.0, colors.text)
                            .margin_t(Space::GROUP),
                    ),
            );
        }
        card(
            colors,
            StatCard {
                key: "stats-card-cards",
                title: "Cards",
                subtitle: None,
                side: None,
            },
        )
        .child(tiles)
    }
}
