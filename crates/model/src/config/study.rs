//! The `[study]` table: leech handling.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;
use super::checked_field;
/// Local study preferences stored in `[study]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StudyConfig {
    #[serde(deserialize_with = "leech_enabled_field")]
    pub leech_enabled: bool,
}

impl Default for StudyConfig {
    fn default() -> Self {
        Self {
            leech_enabled: true,
        }
    }
}

checked_field!(
    leech_enabled_field,
    bool,
    "study.leech_enabled",
    true,
    |_| true
);
