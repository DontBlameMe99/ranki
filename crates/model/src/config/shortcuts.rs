//! The `[shortcuts]` table: one key per action, by id.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

/// The longest stored sequence, matching the old `[study]` answer keys.
pub const MAX_KEY_CHARS: usize = 24;

/// Key overrides saved in `[shortcuts]`.
///
/// A missing id uses the action's default key, and an empty value disables the
/// action. The window owns the ids and their defaults, so this table stores
/// only what differs from them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, String>);

impl Shortcuts {
    /// The saved key for an action, if it overrides its default.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&str> {
        self.0.get(id).map(String::as_str)
    }

    /// Saves a key for an action, trimmed. Returns whether its length fits.
    pub fn insert(&mut self, id: impl Into<String>, key: &str) -> bool {
        let trimmed = key.trim();
        if trimmed.chars().count() > MAX_KEY_CHARS {
            return false;
        }
        self.0.insert(id.into(), trimmed.to_owned());
        true
    }

    /// Drops an override, so the action uses its default again.
    pub fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    /// Whether no action overrides its default.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Drops every override.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

impl<'de> Deserialize<'de> for Shortcuts {
    fn deserialize<D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let saved = BTreeMap::<String, String>::deserialize(deserializer)?;
        let mut shortcuts = Self::default();
        for (id, key) in saved {
            shortcuts.insert(id, &key);
        }
        Ok(shortcuts)
    }
}

#[cfg(test)]
mod tests {
    use super::Shortcuts;

    #[test]
    fn an_override_is_stored_trimmed() {
        let mut shortcuts = Shortcuts::default();
        assert!(shortcuts.insert("again", "  q "));
        assert_eq!(shortcuts.get("again"), Some("q"));
        assert!(!shortcuts.is_empty());
    }

    #[test]
    fn an_over_long_sequence_is_refused() {
        let mut shortcuts = Shortcuts::default();
        assert!(!shortcuts.insert("again", &"a".repeat(25)));
        assert!(shortcuts.is_empty());
    }

    #[test]
    fn removing_and_clearing_overrides_restores_defaults() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.insert("again", "q");
        shortcuts.insert("browse", "w");
        shortcuts.remove("again");
        assert_eq!(shortcuts.get("again"), None);
        shortcuts.clear();
        assert!(shortcuts.is_empty());
    }

    #[test]
    fn a_deserialized_table_keeps_the_valid_keys() {
        let shortcuts: Shortcuts = toml::from_str(
            "again = 'q'\nbrowse = 'this is too long to be a key'",
        )
        .expect("table");
        assert_eq!(shortcuts.get("again"), Some("q"));
        assert_eq!(shortcuts.get("browse"), None);
    }
}
