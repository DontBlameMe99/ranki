//! The `[backup]` table: automatic collection backups on launch.

#![expect(
    clippy::unnecessary_wraps,
    reason = "serde field validators must return Result"
)]

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::invalid;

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
    bool::deserialize(deserializer).map_or_else(
        |_| {
            invalid("backup.enabled");
            Ok(true)
        },
        Ok,
    )
}

fn keep_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    match u32::deserialize(deserializer) {
        Ok(value) if value <= MAX_BACKUP_KEEP => Ok(value),
        _ => {
            invalid("backup.keep");
            Ok(DEFAULT_BACKUP_KEEP)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BackupConfig, MAX_BACKUP_KEEP};
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn backup_defaults_are_stable() {
        let backup = BackupConfig::default();
        assert!(backup.enabled);
        assert_eq!(backup.keep, 10);
        assert_eq!(parse("").backup, backup);
        assert_eq!(Settings::default().backup, backup);
    }

    #[test]
    fn backup_section_is_parsed() {
        let config = parse("[backup]\nenabled = false\nkeep = 3\n");
        assert!(!config.backup.enabled);
        assert_eq!(config.backup.keep, 3);
        let text = toml::to_string(&config).unwrap();
        assert_eq!(parse(&text), config);
    }

    #[test]
    fn backup_invalid_values_and_unknown_keys_fall_back_by_field() {
        let config =
            parse("[backup]\nenabled = 'yes'\nkeep = -1\nschedule = 'daily'\n");
        assert!(config.backup.enabled);
        assert_eq!(config.backup.keep, 10);

        let config = parse("[backup]\nkeep = 1000\n");
        assert_eq!(config.backup.keep, 10);

        let config = parse(&format!("[backup]\nkeep = {MAX_BACKUP_KEEP}\n"));
        assert_eq!(config.backup.keep, MAX_BACKUP_KEEP);
    }
}
