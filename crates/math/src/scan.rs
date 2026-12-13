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
