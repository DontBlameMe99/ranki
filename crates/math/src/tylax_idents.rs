//! The Typst names the LaTeX writer does not read back.
//!
//! `Tylax` writes `\subsetneq` in the editor as `subsetneq`, and its reverse
//! pass leaves that word as literal letters. The table records what each such
//! word stands for, so a save puts the math back. Every row is produced from
//! `Tylax` itself, and `tests/parity.rs` fails when the two part ways.

use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("tylax_idents.tsv");

/// Words that no `MathJax` command produces, with what they draw.
const EXTRA: &[(&str, &str)] = &[
    // Typst's division slash, which `Tylax` writes for `/`.
    ("slash", "/"),
    // Operators and logos no symbol command produces.
    ("hom", "\\hom"),
    ("TeX", "\\TeX"),
    ("LaTeX", "\\LaTeX"),
];

/// What one leftover Typst identifier stands for, as LaTeX.
pub fn replacement(identifier: &str) -> Option<&'static str> {
    if let Some(found) = replacements().get(identifier) {
        return Some(found);
    }
    EXTRA
        .iter()
        .find(|(word, _)| *word == identifier)
        .map(|(_, latex)| *latex)
}

fn replacements() -> &'static HashMap<&'static str, &'static str> {
    static REPLACEMENTS: OnceLock<HashMap<&'static str, &'static str>> =
        OnceLock::new();
    REPLACEMENTS.get_or_init(|| {
        TABLE
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .collect()
    })
}

#[cfg(test)]
mod tests {

    use tylax::T2LOptions;

    use super::TABLE;
    use crate::glyphs::{commands, mathjax_glyph};

    /// Whether the LaTeX writer already turns `identifier` back into math.
    fn understood(identifier: &str) -> bool {
        let options = T2LOptions {
            math_only: true,
            ..T2LOptions::default()
        };
        let field = format!("${identifier}$");
        let result = tylax::typst_to_latex_with_diagnostics(&field, &options);
        !result.output.contains(identifier)
    }

    /// Every identifier `Tylax` writes for a symbol and cannot read back.
    fn expected() -> Vec<(String, String)> {
        let found: Vec<(String, String, bool)> =
            commands().filter_map(row_for).collect();
        let mut rows: Vec<(String, String)> = Vec::new();
        for row in found {
            add(&mut rows, row);
        }
        rows.sort();
        rows
    }

    /// Adds one row, letting a name that matches its own command replace one
    /// that only draws the same glyph: `top` is `\top`, not `\intercal`.
    fn add(
        rows: &mut Vec<(String, String)>,
        (word, replacement, named): (String, String, bool),
    ) {
        let Some((_, latex)) =
            rows.iter_mut().find(|(known, _)| *known == word)
        else {
            rows.push((word, replacement));
            return;
        };
        if named {
            *latex = replacement;
        }
    }

    /// The identifier and its LaTeX for one command, when the writer drops it.
    fn row_for(name: &'static str) -> Option<(String, String, bool)> {
        mathjax_glyph(name)?;
        let body = format!("\\{name}");
        let result = tylax::latex_math_to_typst_with_diagnostics(&body);
        if !result.warnings.is_empty() {
            return None;
        }
        let word = result.output.trim();
        if !is_identifier(word) || understood(word) {
            return None;
        }
        let named = name.eq_ignore_ascii_case(word);
        // The command, not the character: a character such as `⊥` reads back
        // as `\perp`, so the span would move on the next save.
        Some((word.to_owned(), format!("\\{name}"), named))
    }

    /// Whether `word` is one Typst name rather than an expression.
    fn is_identifier(word: &str) -> bool {
        word.starts_with(|letter: char| letter.is_ascii_alphabetic())
            && word
                .chars()
                .all(|letter| letter.is_ascii_alphanumeric() || letter == '.')
    }

    fn rows() -> Vec<(String, String)> {
        TABLE
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let (word, latex) = line.split_once('\t')?;
                Some((word.to_owned(), latex.to_owned()))
            })
            .collect()
    }

    #[test]
    fn the_table_matches_tylax() {
        let found = expected();
        assert_eq!(
            rows(),
            found,
            "the Typst identifier table is stale, run `cargo test -p ranki-math \\
             --lib rewrite_tylax_idents -- --ignored`"
        );
    }
}
