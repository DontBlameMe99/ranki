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
}
