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
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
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
        if self.map.insert(id.into(), trimmed.to_owned()).is_none() {
            self.len += 1;
        }
        true
    }

    pub fn remove(&mut self, id: &str) {
        if self.map.remove(id).is_some() {
            self.len -= 1;
        }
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
