//! The `[sync]` table and the `AnkiWeb` host key it points at.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;
use super::section_value;
use super::warn;

/// Raw sync settings. The host key is a path or environment value only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "sync has independent enable and automatic flags"
)]
#[serde(default, deny_unknown_fields)]
pub struct SyncConfig {
    #[serde(deserialize_with = "sync_enabled_field")]
    pub enabled: bool,
    #[serde(alias = "auto", deserialize_with = "sync_auto_field")]
    pub auto_sync: bool,
    #[serde(deserialize_with = "sync_username_field")]
    pub username: Option<String>,
    #[serde(alias = "hkey_file", deserialize_with = "key_file_field")]
    pub key_file: Option<String>,
    #[serde(deserialize_with = "retries_field")]
    pub retries: u8,
    #[serde(deserialize_with = "backoff_field")]
    pub backoff_ms: u64,
    #[serde(deserialize_with = "endpoint_field")]
    pub endpoint: Option<String>,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_sync: true,
            username: None,
            key_file: None,
            retries: 2,
            backoff_ms: 1_000,
            endpoint: None,
        }
    }
}

/// Resolved sync settings. Passwords are never part of this struct.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "sync has independent enable and automatic flags"
)]
pub struct SyncSettings {
    pub enabled: bool,
    pub auto: bool,
    pub username: Option<String>,
    pub hkey_file: Option<PathBuf>,
    pub retries: u8,
    pub backoff_ms: u64,
    pub endpoint: Option<String>,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            auto: true,
            username: None,
            hkey_file: None,
            retries: 2,
            backoff_ms: 1_000,
            endpoint: None,
        }
    }
}

/// Upper bound for one host key read from a file or the environment.
const SYNC_KEY_MAX_LEN: usize = 256;

/// Whether a value looks like one `AnkiWeb` host key.
#[must_use]
pub fn valid_sync_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= SYNC_KEY_MAX_LEN
        && value.chars().all(|character| character.is_ascii_graphic())
}

/// Reads a private host-key file, returning `None` for unusable contents.
#[must_use]
pub fn read_sync_key(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        let mode = fs::metadata(path).ok()?.permissions().mode();
        if mode & 0o077 != 0 {
            return None;
        }
    }
    let text = fs::read_to_string(path).ok()?;
    let key = text.trim();
    valid_sync_key(key).then(|| key.to_owned())
}

const SYNC_KEYS: &[&str] = &[
    "enabled",
    "auto_sync",
    "username",
    "key_file",
    "retries",
    "backoff_ms",
    "endpoint",
];

pub(super) fn section(root: &toml::Table) -> SyncConfig {
    let Some(value) = root.get("sync") else {
        return SyncConfig::default();
    };
    let Some(source) = value.as_table() else {
        warn("[sync] must be a table; using defaults");
        return SyncConfig::default();
    };
    let mut table = source.clone();
    for (alias, canonical) in [("auto", "auto_sync"), ("hkey_file", "key_file")]
    {
        if let Some(value) = table.remove(alias) {
            table.entry(canonical.to_owned()).or_insert(value);
        }
    }
    let declared_auto = table.get("auto_sync").and_then(toml::Value::as_bool);
    let explicit_enabled = table.contains_key("enabled");
    let mut sync: SyncConfig =
        section_value(&toml::Value::Table(table), "sync", SYNC_KEYS, &[]);
    let credential_configured =
        sync.key_file.is_some() || sync.username.is_some();
    if !explicit_enabled
        && (declared_auto == Some(true)
            || (declared_auto != Some(false) && credential_configured))
    {
        sync.enabled = true;
    }
    sync
}

fn optional_text<'de, D>(
    deserializer: D,
    key: &str,
) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, key, None, |value| {
        value.as_ref().is_some_and(|text| !text.trim().is_empty())
    })
}

unchecked_field!(sync_enabled_field, bool, "sync.enabled", false);
unchecked_field!(sync_auto_field, bool, "sync.auto_sync", true);
fn sync_username_field<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    optional_text(deserializer, "sync.username")
}

fn key_file_field<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    optional_text(deserializer, "sync.key_file")
}

fn retries_field<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "sync.retries", 2, |value| *value <= 5)
}

fn backoff_field<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "sync.backoff_ms", 1_000, |value| {
        *value <= 10_000
    })
}

fn endpoint_field<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    optional_text(deserializer, "sync.endpoint")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::config::DataPaths;
    use crate::config::Settings;
    use crate::config::parse;

    #[test]
    fn declared_auto_sync_enables_sync_without_an_explicit_flag() {
        let config = parse(
            "[sync]\nauto_sync = true\nkey_file = '/keys/ranki'\nendpoint = 'http://127.0.0.1:8765'\n",
        );
        assert!(config.sync.enabled);
        assert!(config.sync.auto_sync);
        assert_eq!(config.sync.key_file.as_deref(), Some("/keys/ranki"));
        assert_eq!(
            config.sync.endpoint.as_deref(),
            Some("http://127.0.0.1:8765")
        );
        let text = toml::to_string(&config).expect("serialize config");
        assert!(text.contains("auto_sync = true"), "{text}");
        assert!(text.contains("key_file = \"/keys/ranki\""), "{text}");
        assert!(!text.contains("hkey_file"), "{text}");
        let settings = Settings::resolve(&config, DataPaths::default());
        assert!(settings.sync.enabled);
        assert!(settings.sync.auto);
        assert_eq!(
            settings.sync.hkey_file.as_deref(),
            Some(Path::new("/keys/ranki"))
        );
        assert_eq!(
            settings.sync.endpoint.as_deref(),
            Some("http://127.0.0.1:8765")
        );
    }
}
