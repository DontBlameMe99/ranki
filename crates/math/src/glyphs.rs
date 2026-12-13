use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("glyphs.tsv");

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

/// The character `MathJax` 3.2 draws for command, written without its leading backslash.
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
