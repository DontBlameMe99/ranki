//! The `[backup]` table: automatic collection backups on launch.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;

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

fn enabled_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "backup.enabled", true, |_| true)
}

fn keep_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "backup.keep", DEFAULT_BACKUP_KEEP, |value| {
        *value <= MAX_BACKUP_KEEP
    })
}
