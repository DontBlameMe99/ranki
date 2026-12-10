//! The presets the card color picker offers in each appearance.

use std::sync::LazyLock;

use rune::Color;

use super::{Theme, parse_hex_color};

/// A preset offered by the card color picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorSwatch {
    pub name: &'static str,
    /// CSS value written into the card markup. `inherit` clears an override.
    pub hex: &'static str,
    pub color: Option<Color>,
}

/// Picker order and CSS value of each preset, per appearance.
const MOCHA_HEXES: [(&str, &str); 9] = [
    ("Default", "inherit"),
    ("Text", "#cdd6f4"),
    ("Mauve", "#cba6f7"),
    ("Red", "#f38ba8"),
    ("Peach", "#fab387"),
    ("Yellow", "#f9e2af"),
    ("Green", "#a6e3a1"),
    ("Teal", "#94e2d5"),
    ("Blue", "#89b4fa"),
];

const LATTE_HEXES: [(&str, &str); 9] = [
    ("Default", "inherit"),
    ("Text", "#4c4f69"),
    ("Mauve", "#8839ef"),
    ("Red", "#d20f39"),
    ("Peach", "#fe640b"),
    ("Yellow", "#e5c890"),
    ("Green", "#40a02b"),
    ("Teal", "#179299"),
    ("Blue", "#1e66f5"),
];

/// Builds one appearance's swatches from its hex table.
fn swatches(hexes: &[(&'static str, &'static str); 9]) -> [ColorSwatch; 9] {
    hexes.map(|(name, hex)| ColorSwatch {
        name,
        hex,
        // `inherit` clears an override, so it carries no color of its own.
        color: if hex == "inherit" {
            None
        } else {
            parse_hex_color(hex)
        },
    })
}

static MOCHA_SWATCHES: LazyLock<[ColorSwatch; 9]> =
    LazyLock::new(|| swatches(&MOCHA_HEXES));

static LATTE_SWATCHES: LazyLock<[ColorSwatch; 9]> =
    LazyLock::new(|| swatches(&LATTE_HEXES));

#[must_use]
pub fn card_colors(theme: Theme) -> &'static [ColorSwatch] {
    match theme {
        Theme::Amoled | Theme::Dark => &MOCHA_SWATCHES[..],
        Theme::Light => &LATTE_SWATCHES[..],
    }
}
