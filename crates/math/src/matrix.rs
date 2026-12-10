//! The parentheses a matrix draws.
//!
//! Typst draws `mat(...)` in parentheses, and a note Ranki writes stores that
//! as `pmatrix`. A note from elsewhere can hold a bare `matrix`, which
//! `MathJax` draws without delimiters, so the card draws that matrix in the
//! parentheses a matrix has, unless the author already bracketed it.

/// The matrix environments that draw a pair of parentheses.
const BARE: [&str; 2] = ["matrix", "smallmatrix"];

/// Delimiters that open a pair the author wrote around a matrix.
const OPENERS: &[&str] = &[
    "(",
    "[",
    "\\{",
    "|",
    "\\|",
    "\\lparen",
    "\\lbrack",
    "\\lbrace",
    "\\langle",
    "\\lvert",
    "\\lVert",
    "\\vert",
    "\\Vert",
    "\\lgroup",
    "\\lfloor",
    "\\lceil",
    "\\ulcorner",
    "\\lmoustache",
];

/// Draws every bare matrix in the parentheses a matrix has.
///
/// Brackets the author wrote around the matrix stay the only ones:
/// `\left\{ \begin{matrix} ... \end{matrix} \right\}` and
/// `( \begin{matrix} ... \end{matrix} )` gain no second pair.
pub fn parenthesized(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    // Whether each open matrix was rewritten, innermost last.
    let mut drawn: Vec<bool> = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = latex.get(cursor..) {
        let Some(offset) = rest.find('\\') else {
            output.push_str(rest);
            break;
        };
        let at = cursor.saturating_add(offset);
        output.push_str(latex.get(cursor..at).unwrap_or_default());
        let (end, replacement) = step(latex, at, &mut drawn);
        cursor = end;
        if let Some(text) = replacement {
            output.push_str(text);
        } else {
            output.push_str(latex.get(at..end).unwrap_or_default());
        }
    }
    output
}

/// How the control sequence at `at` is written: the byte just past it, and the
/// `pmatrix` name when a bare matrix gains its parentheses.
fn step(
    latex: &str,
    at: usize,
    drawn: &mut Vec<bool>,
) -> (usize, Option<&'static str>) {
    let (name, next) = control_word(latex, at);
    if name == "text"
        && let Some(end) = group_end(latex, next)
    {
        return (end, None);
    }
    if !matches!(name, "begin" | "end") {
        return (next, None);
    }
    let Some((environment, end)) = braced(latex, next) else {
        return (next, None);
    };
    if !BARE.contains(&environment) {
        return (end, None);
    }
    let drawn_open = if name == "end" {
        drawn.pop().unwrap_or(false)
    } else {
        let open = !bracketed(latex, at);
        drawn.push(open);
        open
    };
    if !drawn_open {
        return (end, None);
    }
    let replacement = if name == "begin" {
        "\\begin{pmatrix}"
    } else {
        "\\end{pmatrix}"
    };
    (end, Some(replacement))
}

/// The control sequence at `at` without its backslash, and what follows it.
fn control_word(latex: &str, at: usize) -> (&str, usize) {
    let start = at.saturating_add(1);
    let after = latex.get(start..).unwrap_or_default();
    let letters = after.chars().take_while(char::is_ascii_alphabetic).count();
    let length = if letters == 0 {
        after.chars().next().map_or(0, char::len_utf8)
    } else {
        letters
    };
    let end = start.saturating_add(length);
    (latex.get(start..end).unwrap_or_default(), end)
}

/// The name inside the brace group at `cursor`, and what follows the group.
fn braced(latex: &str, cursor: usize) -> Option<(&str, usize)> {
    let start = skip_spaces(latex, cursor);
    let rest = latex.get(start..)?.strip_prefix('{')?;
    let close = rest.find('}')?;
    Some((
        rest.get(..close)?,
        start.saturating_add(close).saturating_add(2),
    ))
}

/// Index just past the balanced brace group at `cursor`, when one starts there.
fn group_end(latex: &str, cursor: usize) -> Option<usize> {
    let start = skip_spaces(latex, cursor);
    let rest = latex.get(start..)?.strip_prefix('{')?;
    let mut depth = 1usize;
    for (offset, character) in rest.char_indices() {
        depth = match character {
            '{' => depth.saturating_add(1),
            '}' => depth.checked_sub(1)?,
            _ => depth,
        };
        if depth == 0 {
            return Some(start.saturating_add(offset).saturating_add(2));
        }
    }
    None
}

/// Whether the author already put a delimiter right before the matrix at `at`.
fn bracketed(latex: &str, at: usize) -> bool {
    let before = latex.get(..at).unwrap_or_default().trim_end();
    OPENERS.iter().any(|opener| before.ends_with(opener))
}

/// The first byte that is not whitespace, at or after `cursor`.
fn skip_spaces(latex: &str, cursor: usize) -> usize {
    let rest = latex.get(cursor..).unwrap_or_default();
    cursor.saturating_add(rest.len().saturating_sub(rest.trim_start().len()))
}

#[cfg(test)]
mod tests {
    use super::parenthesized;

    #[test]
    fn a_bare_matrix_draws_its_parentheses() {
        assert_eq!(
            parenthesized(r"\begin{matrix} 1 & 2 \end{matrix}"),
            r"\begin{pmatrix} 1 & 2 \end{pmatrix}"
        );
        assert_eq!(
            parenthesized(r"\begin{smallmatrix} a \end{smallmatrix}"),
            r"\begin{pmatrix} a \end{pmatrix}"
        );
        assert_eq!(
            parenthesized(r"x \begin{matrix} a \end{matrix}"),
            r"x \begin{pmatrix} a \end{pmatrix}"
        );
    }

    #[test]
    fn the_authors_brackets_stay_the_only_ones() {
        for latex in [
            r"\left(\begin{matrix} a \end{matrix}\right)",
            r"\left\{\begin{matrix} a \end{matrix}\right\}",
            r"\left[\begin{matrix} a \end{matrix}\right]",
            r"\left\langle\begin{matrix} a \end{matrix}\right\rangle",
            r"(\begin{matrix} a \end{matrix})",
            r"\{\begin{matrix} a \end{matrix}\}",
            r"\begin{Bmatrix} a \end{Bmatrix}",
            r"\begin{pmatrix} a \end{pmatrix}",
        ] {
            assert_eq!(parenthesized(latex), latex, "{latex}");
        }
    }

    #[test]
    fn a_matrix_beside_brackets_draws_its_own() {
        assert_eq!(
            parenthesized(r"\left(1 + \begin{matrix} a \end{matrix}\right)"),
            r"\left(1 + \begin{pmatrix} a \end{pmatrix}\right)"
        );
        // A matrix inside a command's argument is still a matrix.
        assert_eq!(
            parenthesized(
                r"\frac{\begin{matrix} a \end{matrix}}{\begin{matrix} b \end{matrix}}"
            ),
            r"\frac{\begin{pmatrix} a \end{pmatrix}}{\begin{pmatrix} b \end{pmatrix}}"
        );
    }

    #[test]
    fn nested_matrices_keep_their_pairs() {
        assert_eq!(
            parenthesized(
                r"\begin{matrix} \begin{matrix} a \end{matrix} \end{matrix}"
            ),
            r"\begin{pmatrix} \begin{pmatrix} a \end{pmatrix} \end{pmatrix}"
        );
        assert_eq!(
            parenthesized(
                r"\left(\begin{matrix} \begin{matrix} a \end{matrix} \end{matrix}\right)"
            ),
            r"\left(\begin{matrix} \begin{pmatrix} a \end{pmatrix} \end{matrix}\right)"
        );
    }

    // Generated matrix trees: bare matrices gain parentheses exactly when
    // the author did not bracket them, at any nesting (c81c3ecc, 2f7ddc80).
    use proptest::prelude::*;

    use super::OPENERS;

    struct Built {
        text: String,
        pmatrix: usize,
        unbracketed: usize,
        root_bare: bool,
    }

    fn next(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *state >> 33
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one match builds every tree shape"
    )]
    fn build_tree(depth: u32, state: &mut u64) -> Built {
        let pick = next(state).rem_euclid(if depth == 0 { 2 } else { 6 });
        match pick {
            0 => {
                let atom = ["x", "1", "a+b"][(next(state) % 3) as usize];
                Built {
                    text: atom.to_owned(),
                    pmatrix: 0,
                    unbracketed: 0,
                    root_bare: false,
                }
            }
            1 => {
                let inner = build_tree(depth.saturating_sub(1), state);
                let env = ["matrix", "smallmatrix"][(next(state) % 2) as usize];
                Built {
                    text: format!(
                        "\\begin{{{env}}}{}\\end{{{env}}}",
                        inner.text
                    ),
                    pmatrix: inner.pmatrix,
                    unbracketed: inner.unbracketed.saturating_add(1),
                    root_bare: true,
                }
            }
            2 => {
                let inner = build_tree(depth.saturating_sub(1), state);
                Built {
                    text: format!(
                        "\\begin{{pmatrix}}{}\\end{{pmatrix}}",
                        inner.text
                    ),
                    pmatrix: inner.pmatrix.saturating_add(1),
                    unbracketed: inner.unbracketed,
                    root_bare: false,
                }
            }
            3 => {
                let inner = build_tree(depth.saturating_sub(1), state);
                let pairs = [
                    ("(", ")"),
                    ("[", "]"),
                    ("\\{", "\\}"),
                    ("|", "|"),
                    ("\\lparen", "\\rparen"),
                    ("\\lbrace", "\\rbrace"),
                    ("\\langle", "\\rangle"),
                    ("\\lfloor", "\\rfloor"),
                ];
                let (open, close) = pairs[(next(state) % 8) as usize];
                Built {
                    text: format!("{open}{}{close}", inner.text),
                    pmatrix: inner.pmatrix,
                    unbracketed: inner
                        .unbracketed
                        .saturating_sub(usize::from(inner.root_bare)),
                    root_bare: false,
                }
            }
            4 => {
                let top = build_tree(depth.saturating_sub(1), state);
                let bottom = build_tree(depth.saturating_sub(1), state);
                Built {
                    text: format!("\\frac{{{}}}{{{}}}", top.text, bottom.text),
                    pmatrix: top.pmatrix.saturating_add(bottom.pmatrix),
                    unbracketed: top
                        .unbracketed
                        .saturating_add(bottom.unbracketed),
                    root_bare: false,
                }
            }
            _ => {
                let left = build_tree(depth.saturating_sub(1), state);
                let right = build_tree(depth.saturating_sub(1), state);
                Built {
                    text: format!("{} + {}", left.text, right.text),
                    pmatrix: left.pmatrix.saturating_add(right.pmatrix),
                    unbracketed: left
                        .unbracketed
                        .saturating_add(right.unbracketed),
                    root_bare: left.root_bare,
                }
            }
        }
    }

    fn bracketed_before(out: &str, at: usize) -> bool {
        let before = out.get(..at).unwrap_or_default().trim_end();
        OPENERS.iter().any(|opener| before.ends_with(opener))
    }

    /// Every bare matrix left in `out` sits right behind an author bracket.
    fn bare_matrices_bracketed(out: &str) -> bool {
        ["\\begin{matrix}", "\\begin{smallmatrix}"]
            .iter()
            .all(|bare| {
                out.match_indices(bare)
                    .all(|(at, _)| bracketed_before(out, at))
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn generated_trees_gain_exactly_the_missing_parentheses(seed in any::<u64>()) {
            let mut state = seed.max(1);
            let built = build_tree(3, &mut state);
            let out = parenthesized(&built.text);
            let want = built.pmatrix.saturating_add(built.unbracketed);
            prop_assert_eq!(out.matches("\\begin{pmatrix}").count(), want, "{}", built.text);
            prop_assert_eq!(out.matches("\\end{pmatrix}").count(), want, "{}", built.text);
            prop_assert_eq!(
                out.matches("\\begin{").count(),
                out.matches("\\end{").count(),
                "{}",
                built.text
            );
            prop_assert!(
                bare_matrices_bracketed(&out),
                "bare matrix in {out} from {}",
                built.text
            );
            prop_assert_eq!(parenthesized(&out), out, "{}", built.text);
        }

    }

    #[test]
    fn text_bodies_mentioning_matrices_are_untouched() {
        let source = "\\text{\\begin{matrix} see matrix}";
        assert_eq!(parenthesized(source), source);
    }
}
