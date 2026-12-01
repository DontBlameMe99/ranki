//! Shared configuration schema, validation, and resolved settings.
//!
//! One module per `config.toml` section. [`Config`] is the root table, and
//! [`parse`] reads it while falling back field by field.

mod backup;
mod defaults;
mod scheduler;
mod settings;
mod study;
mod sync;
mod ui;

use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use backup::BackupConfig;
pub use backup::DEFAULT_BACKUP_KEEP;
pub use backup::MAX_BACKUP_KEEP;
pub use defaults::DefaultsConfig;
pub use defaults::MAX_LIMIT;
pub use scheduler::SchedulerConfig;
pub use settings::DataPaths;
pub use settings::Settings;
pub use settings::apply_ui_settings;
pub use study::StudyConfig;
pub use sync::SyncConfig;
pub use sync::SyncSettings;
pub use sync::read_sync_key;
pub use sync::valid_sync_key;
pub use ui::AddCardUi;
pub use ui::MathSyntax;
pub use ui::ThemeChoice;
pub use ui::UiConfig;
pub use ui::UiState;
pub use ui::UiView;

/// Raw TOML configuration. Unknown keys and out-of-range values fall back to
/// defaults with a warning naming the full key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub ui: UiConfig,
    pub scheduler: SchedulerConfig,
    pub sync: SyncConfig,
    pub study: StudyConfig,
    pub backup: BackupConfig,
    pub defaults: DefaultsConfig,
}

const UI_KEYS: &[&str] = &[
    "theme",
    "font_size",
    "review_batch_size",
    "show_keyboard_hints",
    "reduce_motion",
    "math_syntax",
];
const SCHEDULER_KEYS: &[&str] = &[
    "desired_retention",
    "auto_optimize",
    "params",
    "decay",
    "last_optimized",
    "reviews_since",
];

const STUDY_KEYS: &[&str] = &[
    "leech_enabled",
    "again",
    "hard",
    "good",
    "easy",
    "suspend",
    "bury",
];

const BACKUP_KEYS: &[&str] = &["enabled", "keep"];

const DEFAULTS_KEYS: &[&str] = &["rollover", "new_per_day", "reviews_per_day"];

/// Parses a config file, warning and falling back field by field.
#[must_use]
pub fn parse(input: &str) -> Config {
    let Ok(value) = toml::from_str::<toml::Value>(input) else {
        warn("config is not valid TOML; using defaults");
        return Config::default();
    };
    let Some(root) = value.as_table() else {
        warn("config root must be a table; using defaults");
        return Config::default();
    };
    if root.contains_key("general") {
        warn("general is ignored; Ranki manages its own data directory");
    }
    Config {
        ui: section(root, "ui", UI_KEYS),
        scheduler: section(root, "scheduler", SCHEDULER_KEYS),
        sync: sync::section(root),
        study: section(root, "study", STUDY_KEYS),
        backup: section(root, "backup", BACKUP_KEYS),
        defaults: section(root, "defaults", DEFAULTS_KEYS),
    }
}

fn section<T: DeserializeOwned + Default>(
    root: &toml::Table,
    name: &str,
    allowed: &[&str],
) -> T {
    let Some(value) = root.get(name) else {
        return T::default();
    };
    section_value(value, name, allowed)
}

fn section_value<T: DeserializeOwned + Default>(
    value: &toml::Value,
    name: &str,
    allowed: &[&str],
) -> T {
    let Some(table) = value.as_table() else {
        warn(&format!("[{name}] must be a table; using defaults"));
        return T::default();
    };
    let mut cleaned = table.clone();
    cleaned.retain(|key, _| {
        if allowed.contains(&key) {
            true
        } else {
            warn(&format!("{name}.{key} is unknown; ignoring"));
            false
        }
    });
    match toml::Value::Table(cleaned).try_into::<T>() {
        Ok(section) => section,
        Err(error) => {
            warn(&format!(
                "[{name}] could not be read: {error}; using defaults"
            ));
            T::default()
        }
    }
}

fn warn(message: &str) {
    eprintln!("ranki: config: {message}");
}

fn invalid(key: &str) {
    warn(&format!("{key} has an invalid value; using its default"));
}

#[cfg(test)]
mod tests {
    use super::Config;
    use super::parse;
    use crate::Settings;
    use crate::ThemeChoice;

    #[test]
    fn defaults_are_stable() {
        assert_eq!(parse(""), Config::default());
        assert_eq!(Settings::default().theme, ThemeChoice::System);
    }

    #[test]
    fn full_config_is_parsed() {
        let config = parse(
            "[ui]\ntheme = 'light'\nfont_size = 18.0\nreview_batch_size = 40\n\
             show_keyboard_hints = false\n\
             [scheduler]\ndesired_retention = 0.85\n",
        );
        assert_eq!(config.ui.theme, ThemeChoice::Light);
        assert_eq!(config.ui.font_size, 18.0);
        assert_eq!(config.ui.review_batch_size, 40);
        assert!(!config.ui.show_keyboard_hints);
        assert_eq!(config.scheduler.desired_retention, 0.85);
    }

    #[test]
    fn invalid_values_and_unknown_keys_fall_back_by_field() {
        let config = parse(
            "[ui]\nthem = 'dark'\ntheme = 'solarized'\nfont_size = -4\n\
             review_batch_size = 0\nshow_keyboard_hints = 'yes'\n\
             [scheduler]\nparams = [1.0]\ndesired_retention = 2.0\n",
        );
        assert_eq!(config, Config::default());
    }

    #[test]
    fn malformed_toml_uses_defaults() {
        assert_eq!(parse("[general\ncollection = "), Config::default());
    }
}
