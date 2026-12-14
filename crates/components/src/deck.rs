use rune::{El, text};

#[must_use]
pub fn label(name: &str) -> String {
    name.replace("::", " › ")
}

#[must_use]
pub fn path(name: &str) -> El {
    text(label(name))
}
