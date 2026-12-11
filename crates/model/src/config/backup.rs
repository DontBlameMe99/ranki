//! The `[backup]` table: automatic collection backups on launch.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;
use super::checked_field;

/// How many older copies a launch keeps beside the newest one.
pub const MAX_BACKUP_KEEP: u32 = 99;
/// The number of older copies kept when `[backup]` leaves `keep` out.
pub const DEFAULT_BACKUP_KEEP: u32 = 10;

/// Automatic backup settings stored in `[backup]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupConfig {
    #[serde(deserialize_with = "enabled_field")]
    pub enabled: bool,
    #[serde(deserialize_with = "keep_field")]
    pub keep: u32,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            keep: DEFAULT_BACKUP_KEEP,
        }
    }
}

checked_field!(enabled_field, bool, "backup.enabled", true, |_| true);
checked_field!(
    keep_field,
    u32,
    "backup.keep",
    DEFAULT_BACKUP_KEEP,
    |value| *value <= MAX_BACKUP_KEEP
);
