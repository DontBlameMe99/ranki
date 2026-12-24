use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

pub const MAX_KEY_CHARS: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, String>);

impl Shortcuts {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&str> {
        self.0.get(id).map(String::as_str)
    }

    pub fn insert(&mut self, id: impl Into<String>, key: &str) -> bool {
        let trimmed = key.trim();
        if trimmed.chars().count() > MAX_KEY_CHARS {
            return false;
        }
        self.0.insert(id.into(), trimmed.to_owned());
        true
    }

    pub fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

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
