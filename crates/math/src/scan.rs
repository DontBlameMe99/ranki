//! Byte scanners shared by the LaTeX and Typst rewriters.
//!
//! Each scanner takes a byte cursor into the input and returns a byte index
//! into the same input. Callers keep their own adapters where the shape they
//! need differs, such as a slice instead of an end index.

/// Index of the first non-whitespace byte at or after `cursor`.
pub fn skip_spaces(text: &str, cursor: usize) -> usize {
    let rest = text.get(cursor..).unwrap_or_default();
    cursor.saturating_add(rest.len().saturating_sub(rest.trim_start().len()))
}

/// The control word at `at`, without its backslash, and what follows it.
///
/// `at` is the backslash. A lone symbol is one character, so `\ ` and `\,`
/// both name that symbol.
pub fn control_word(text: &str, at: usize) -> (&str, usize) {
    let start = at.saturating_add(1);
    let after = text.get(start..).unwrap_or_default();
    let letters = after.chars().take_while(char::is_ascii_alphabetic).count();
    let length = if letters == 0 {
        after.chars().next().map_or(0, char::len_utf8)
    } else {
        letters
    };
    let end = start.saturating_add(length);
    (text.get(start..end).unwrap_or_default(), end)
}

/// Index just past the brace that closes the group whose content starts at
/// `content`, or `None` when the group never closes.
///
/// With `escape_aware`, a backslash skips the character after it, so `\{`
/// and `\}` do not change the depth.
pub fn balanced_group_end(
    text: &str,
    content: usize,
    escape_aware: bool,
) -> Option<usize> {
    let mut depth = 1usize;
    let mut index = content;
    while let Some(rest) = text.get(index..) {
        let character = rest.chars().next()?;
        if escape_aware && character == '\\' {
            let escaped = rest
                .get(character.len_utf8()..)
                .and_then(|tail| tail.chars().next())
                .map_or(0, char::len_utf8);
            index = index
                .saturating_add(character.len_utf8())
                .saturating_add(escaped);
            continue;
        }
        match character {
            '{' => depth = depth.saturating_add(1),
            '}' if depth == 1 => {
                return Some(index.saturating_add(character.len_utf8()));
            }
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        index = index.saturating_add(character.len_utf8());
    }
    None
}
