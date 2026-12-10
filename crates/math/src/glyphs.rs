//! The character `MathJax` draws for a command.
//!
//! A card shows math as a picture, so this is only what a field reads as when
//! it is plain text: a browse row, a typed answer, or math the renderer cannot
//! lay out. The table is generated from `MathJax` 3.2 with the packages Anki
//! enables, so the plain text matches what Anki draws.
//!
//! `scripts/mathjax-oracle.mjs` writes `glyphs.tsv`, and
//! `tests/parity.rs` fails when the two disagree.

use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("glyphs.tsv");

/// Commands `MathJax` writes as another command, so no symbol map holds them.
///
/// `a_macro_draws_the_character_mathjax_draws` pins each one against the
/// character `MathJax` draws for it.
const MACROS: &[(&str, char)] = &[
    ("dots", '…'),
    ("dotsb", '⋯'),
    ("dotsc", '…'),
    ("dotsi", '⋯'),
    ("dotsm", '⋯'),
    ("dotso", '…'),
    ("iff", '⟺'),
    ("implies", '⟹'),
    ("impliedby", '⟸'),
];

/// The character `MathJax` 3.2 draws for `command`, which is written without its
/// leading backslash.
///
/// ```
/// assert_eq!(ranki_math::mathjax_glyph("subseteq"), Some('⊆'));
/// assert_eq!(ranki_math::mathjax_glyph("frac"), None);
/// ```
#[must_use]
pub fn mathjax_glyph(command: &str) -> Option<char> {
    if let Some(glyph) = glyphs().get(command) {
        return Some(*glyph);
    }
    MACROS
        .iter()
        .find(|(name, _)| *name == command)
        .map(|(_, glyph)| *glyph)
}

/// Every command `MathJax` writes as another, with the character it draws.
#[must_use]
pub const fn macro_glyphs() -> &'static [(&'static str, char)] {
    MACROS
}

/// Every command in the table, in file order.
#[cfg(test)]
pub fn commands() -> impl Iterator<Item = &'static str> {
    TABLE
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .map(|(name, _)| name)
}

fn glyphs() -> &'static HashMap<&'static str, char> {
    static GLYPHS: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    GLYPHS.get_or_init(|| {
        TABLE
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let (name, drawn) = line.split_once('\t')?;
                Some((name, drawn.chars().next()?))
            })
            .collect()
    })
}
