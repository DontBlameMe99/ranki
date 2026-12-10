//! The `[study]` table: leech handling.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;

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

fn leech_enabled_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "study.leech_enabled", true, |_| true)
}
