//! Card count tiles: new, learning, review, and total.

use rune::{El, col, el};

use crate::theme::{Bordered, Palette, Rounding};

use super::{State, card, dot_label, strong};

/// Width at which the count tiles stop fitting side by side.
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
                "Cards that graduated, back in days or months.",
            ),
            (
                "Total",
                totals.total_cards,
                colors.mauve,
                "stats-tile-total",
                "Every card in the collection.",
            ),
        ];
        let mut tiles =
            el().w_full().auto_fit_columns(TILE_MIN_WIDTH).gap(16.0);
        for (name, value, hue, key, help) in counts {
            tiles = tiles.child(
                col()
                    .key(key)
                    .px(20.0)
                    .py(16.0)
                    .rounded(Rounding::Control)
                    .fill(colors.mantle)
                    .help(help)
                    .child(dot_label(hue, name, colors.subtext))
                    .child(
                        strong(value.to_string(), 28.0, colors.text).mt(6.0),
                    ),
            );
        }
        card(colors, "stats-card-cards", "Cards", None, None).child(tiles)
    }
}
