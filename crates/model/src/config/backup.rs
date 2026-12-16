use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;
use super::checked_field;

pub const MAX_BACKUP_KEEP: u32 = 99;
pub const DEFAULT_BACKUP_KEEP: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "backup has independent launch and media flags"
)]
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

#[cfg(test)]
mod tests {
    use crate::config::DataPaths;
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn include_media_defaults_off_and_round_trips_in_the_backup_section() {
        let config = parse("");
        assert!(!config.backup.include_media);

        let config = parse("[backup]\ninclude_media = true\n");
        assert!(config.backup.include_media);
        let text = toml::to_string(&config).expect("serialize config");
        assert!(text.contains("include_media = true"), "{text}");
        let settings = Settings::resolve(&config, DataPaths::default());
        assert!(settings.backup.include_media);
    }
}
