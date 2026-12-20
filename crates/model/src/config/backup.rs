use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked_field;

pub const MAX_BACKUP_KEEP: u32 = 99;
pub const DEFAULT_BACKUP_KEEP: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupConfig {
    #[serde(deserialize_with = "enabled_field")]
    pub enabled: bool,
    #[serde(deserialize_with = "include_media_field")]
    pub include_media: bool,
    #[serde(deserialize_with = "keep_field")]
    pub keep: u32,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            include_media: false,
            keep: DEFAULT_BACKUP_KEEP,
        }
    }
}

checked_field!(enabled_field, bool, "backup.enabled", true, |_| true);
checked_field!(
    include_media_field,
    bool,
    "backup.include_media",
    false,
    |_| true
);
checked_field!(
    keep_field,
    u32,
    "backup.keep",
    DEFAULT_BACKUP_KEEP,
    |value| *value <= MAX_BACKUP_KEEP
);
