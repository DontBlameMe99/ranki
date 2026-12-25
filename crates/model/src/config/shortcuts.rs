use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;

pub const MAX_KEY_CHARS: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shortcuts {
    map: BTreeMap<String, String>,
    len: usize,
}

impl Serialize for Shortcuts {
    fn serialize<S: Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        self.map.serialize(serializer)
    }
}

impl Shortcuts {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&str> {
        self.map.get(id).map(String::as_str)
    }

    pub fn insert(&mut self, id: impl Into<String>, key: &str) -> bool {
        let trimmed = key.trim();
        if trimmed.chars().count() > MAX_KEY_CHARS {
            return false;
        }
        self.map.insert(id.into(), trimmed.to_owned());
        self.len = self.map.len();
        true
    }

    pub fn remove(&mut self, id: &str) {
        self.map.remove(id);
        self.len = self.map.len();
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.len = 0;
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
