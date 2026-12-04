//! Deck paths: the arrow between a deck and each subdeck, drawn the same way
//! everywhere a deck name shows.

use rune::{El, text};

/// A deck name with an arrow for every subdeck: `Parent › Child`.
#[must_use]
pub fn label(name: &str) -> String {
    name.replace("::", " › ")
}

/// A deck path as one text run, so its arrows take the font and ink the rest
/// of the name uses. Callers add their own font, color, and truncation.
#[must_use]
pub fn path(name: &str) -> El {
    text(label(name))
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn a_deck_path_puts_an_arrow_between_each_deck() {
        assert_eq!(label("rbbk"), "rbbk");
        assert_eq!(label("rbbk::spanish::salsa"), "rbbk › spanish › salsa");
    }
}
