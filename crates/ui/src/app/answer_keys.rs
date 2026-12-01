//! Anki `QKeySequence` answer keys: parsing, matching, and display.

use rune::{Key, KeyEvent, Mods};

/// Parses the modifier names of one `QKeySequence`, in order.
fn parse_modifiers(parts: &[&str]) -> Option<Mods> {
    let mut mods = Mods::default();
    for modifier in parts {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" | "option" => mods.alt = true,
            "cmd" | "meta" | "command" => mods.cmd = true,
            _ => return None,
        }
    }
    Some(mods)
}

/// Splits one Anki `QKeySequence` into its modifiers and key name.
fn split_sequence(sequence: &str) -> Option<(Mods, &str)> {
    let trimmed = sequence.trim();
    if trimmed.is_empty() {
        return None;
    }
    // A trailing "+" is the plus key itself: "Ctrl++".
    if trimmed == "+" {
        return Some((Mods::default(), "+"));
    }
    if let Some(prefix) = trimmed.strip_suffix("++") {
        let parts = if prefix.is_empty() {
            Vec::new()
        } else {
            prefix.split('+').map(str::trim).collect::<Vec<_>>()
        };
        let mods = parse_modifiers(&parts)?;
        return Some((mods, "+"));
    }
    let mut parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
    let key = parts.pop()?;
    if key.is_empty() {
        return None;
    }
    let mods = parse_modifiers(&parts)?;
    Some((mods, key))
}

#[derive(Clone, Copy)]
enum NamedKey {
    Space,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

impl NamedKey {
    fn matches(self, event: &KeyEvent) -> bool {
        match self {
            Self::Space => matches!(&event.key, Key::Text(text) if text == " "),
            Self::Enter => matches!(event.key, Key::Enter),
            Self::Escape => matches!(event.key, Key::Escape),
            Self::Tab => matches!(event.key, Key::Tab),
            Self::Backspace => matches!(event.key, Key::Backspace),
            Self::Delete => matches!(event.key, Key::Delete),
            Self::Up => matches!(event.key, Key::Up),
            Self::Down => matches!(event.key, Key::Down),
            Self::Left => matches!(event.key, Key::Left),
            Self::Right => matches!(event.key, Key::Right),
            Self::Home => matches!(event.key, Key::Home),
            Self::End => matches!(event.key, Key::End),
            Self::PageUp => matches!(event.key, Key::PageUp),
            Self::PageDown => matches!(event.key, Key::PageDown),
        }
    }
}

/// Aliases, key variant, and display label for every named answer key.
struct AnswerKeyEntry {
    aliases: &'static [&'static str],
    key: NamedKey,
    label: &'static str,
}

const ANSWER_KEYS: &[AnswerKeyEntry] = &[
    AnswerKeyEntry {
        aliases: &["space"],
        key: NamedKey::Space,
        label: "Space",
    },
    AnswerKeyEntry {
        aliases: &["enter", "return"],
        key: NamedKey::Enter,
        label: "Enter",
    },
    AnswerKeyEntry {
        aliases: &["escape", "esc"],
        key: NamedKey::Escape,
        label: "Esc",
    },
    AnswerKeyEntry {
        aliases: &["tab"],
        key: NamedKey::Tab,
        label: "Tab",
    },
    AnswerKeyEntry {
        aliases: &["backspace"],
        key: NamedKey::Backspace,
        label: "Backspace",
    },
    AnswerKeyEntry {
        aliases: &["delete", "del"],
        key: NamedKey::Delete,
        label: "Delete",
    },
    AnswerKeyEntry {
        aliases: &["up"],
        key: NamedKey::Up,
        label: "Up",
    },
    AnswerKeyEntry {
        aliases: &["down"],
        key: NamedKey::Down,
        label: "Down",
    },
    AnswerKeyEntry {
        aliases: &["left"],
        key: NamedKey::Left,
        label: "Left",
    },
    AnswerKeyEntry {
        aliases: &["right"],
        key: NamedKey::Right,
        label: "Right",
    },
    AnswerKeyEntry {
        aliases: &["home"],
        key: NamedKey::Home,
        label: "Home",
    },
    AnswerKeyEntry {
        aliases: &["end"],
        key: NamedKey::End,
        label: "End",
    },
    AnswerKeyEntry {
        aliases: &["pageup"],
        key: NamedKey::PageUp,
        label: "Page Up",
    },
    AnswerKeyEntry {
        aliases: &["pagedown"],
        key: NamedKey::PageDown,
        label: "Page Down",
    },
];

fn named_answer_key(name: &str) -> Option<&AnswerKeyEntry> {
    ANSWER_KEYS
        .iter()
        .find(|entry| entry.aliases.contains(&name))
}

fn function_key_number(lower_name: &str) -> Option<u8> {
    lower_name.strip_prefix('f')?.parse().ok()
}

/// Whether a sequence names one key, with optional modifiers.
#[must_use]
pub fn is_single_key(sequence: &str) -> bool {
    let Some((_, key)) = split_sequence(sequence) else {
        return false;
    };
    if key.chars().count() == 1 {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    function_key_number(&lower).is_some() || named_answer_key(&lower).is_some()
}

/// Matches one Anki `QKeySequence` string against a key event. The modifiers
/// the sequence names must be held and the rest must not; the primary modifier
/// is `cmd` on macOS and Ctrl elsewhere.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only the named keys can match; every other key falls through"
)]
pub(super) fn answer_key_matches(sequence: &str, event: &KeyEvent) -> bool {
    let Some((wanted, key)) = split_sequence(sequence) else {
        return false;
    };
    // `cmd` is the platform's primary modifier: ⌘ on macOS, Ctrl elsewhere.
    if (wanted.cmd || wanted.ctrl) != event.mods.cmd {
        return false;
    }
    if key.chars().count() == 1 {
        let wanted_char = key.chars().next().map(|ch| ch.to_ascii_lowercase());
        // A symbol carries the modifiers that typed it: Shift+2 types "@" on a
        // US layout, AltGr+Q on a German one. So a symbol the sequence names
        // without Shift or Alt matches whatever produced that character, while
        // letters, digits and the primary modifier stay exact.
        let symbol = wanted_char.is_some_and(|ch| !ch.is_ascii_alphanumeric());
        let bare = !wanted.shift && !wanted.alt;
        if !(symbol && bare)
            && (event.mods.shift != wanted.shift
                || event.mods.alt != wanted.alt)
        {
            return false;
        }
        return match &event.key {
            Key::Text(text) => single_char(text) == wanted_char,
            Key::Command(ch) => Some(*ch) == wanted_char,
            _ => false,
        };
    }
    if event.mods.shift != wanted.shift || event.mods.alt != wanted.alt {
        return false;
    }
    let named = key.to_ascii_lowercase();
    if let Some(index) = function_key_number(&named) {
        return matches!(event.key, Key::Function(value) if value == index);
    }
    named_answer_key(&named).is_some_and(|entry| entry.key.matches(event))
}

/// The label a configured answer key shows on a rating cell and in the help
/// sheet: "ctrl+shift+k" reads as "Ctrl+Shift+K".
#[must_use]
pub fn display_answer_key(sequence: &str) -> String {
    let Some((mods, key)) = split_sequence(sequence) else {
        return String::new();
    };
    let mut parts = Vec::new();
    if mods.ctrl {
        parts.push(String::from("Ctrl"));
    }
    if mods.alt {
        parts.push(String::from("Alt"));
    }
    if mods.shift {
        parts.push(String::from("Shift"));
    }
    if mods.cmd {
        parts.push(String::from("Cmd"));
    }
    let named = key.to_ascii_lowercase();
    let label = named_answer_key(&named).map_or_else(
        || named.to_uppercase(),
        |entry| String::from(entry.label),
    );
    parts.push(label);
    parts.join("+")
}

pub(super) fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(ch.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent, Mods};

    use super::{answer_key_matches, is_single_key};

    fn key(text: &str, mods: Mods) -> KeyEvent {
        KeyEvent {
            key: Key::Text(text.to_owned()),
            mods,
        }
    }

    #[test]
    fn function_keys_are_single_key_sequences() {
        assert!(is_single_key("f5"));
        assert!(is_single_key("F12"));
        assert!(!is_single_key("fabc"));
        assert!(!is_single_key("f256"));
        assert!(!is_single_key("function"));
    }

    #[test]
    fn a_symbol_matches_however_it_was_typed() {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        // Shift+2 types "@" on a US layout, and AltGr+Q types it on a German one.
        assert!(answer_key_matches("@", &key("@", shift)));
        assert!(answer_key_matches("@", &key("@", Mods::default())));
        assert!(answer_key_matches(
            "@",
            &key(
                "@",
                Mods {
                    alt: true,
                    ..Mods::default()
                }
            )
        ));
        assert!(!answer_key_matches("@", &key("2", shift)));
    }

    #[test]
    fn letters_and_modified_sequences_keep_their_modifiers() {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        // `cmd` is the primary modifier a real Ctrl press reports off macOS.
        let ctrl = Mods {
            cmd: true,
            ..Mods::default()
        };
        assert!(answer_key_matches("a", &key("a", Mods::default())));
        assert!(!answer_key_matches("a", &key("a", shift)));
        assert!(answer_key_matches("shift+y", &key("y", shift)));
        assert!(!answer_key_matches("shift+y", &key("y", Mods::default())));
        // The primary modifier still guards the plain digit ratings.
        assert!(answer_key_matches("3", &key("3", Mods::default())));
        assert!(!answer_key_matches("3", &key("3", ctrl)));
        // A digit is not a symbol: Alt+3 still types "3" on X11, and grading
        // there would be a surprise.
        assert!(!answer_key_matches(
            "3",
            &key(
                "3",
                Mods {
                    alt: true,
                    ..Mods::default()
                }
            )
        ));
    }
}
