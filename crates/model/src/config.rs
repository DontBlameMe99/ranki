//! Shared configuration schema, validation, and resolved settings.
//!
//! One module per `config.toml` section. [`Config`] is the root table, and
//! [`parse`] reads it while falling back field by field.

mod backup;
mod defaults;
mod scheduler;
mod settings;
mod shortcuts;
mod study;
mod sync;
mod ui;
use serde::Deserialize;
use serde::Deserializer;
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
pub use settings::apply_shortcuts_settings;
pub use settings::apply_ui_settings;
pub use shortcuts::MAX_KEY_CHARS;
pub use shortcuts::Shortcuts;
pub use study::StudyConfig;
pub use sync::SyncConfig;
pub use sync::SyncSettings;
pub use sync::read_sync_key;
pub use sync::valid_sync_key;
pub use ui::MathSyntax;
pub use ui::ThemeChoice;
pub use ui::UiConfig;
pub use ui::UiState;

/// Raw TOML configuration. Unknown keys and out-of-range values fall back to
/// defaults with a warning naming the full key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub ui: UiConfig,
    pub scheduler: SchedulerConfig,
    pub sync: SyncConfig,
    pub study: StudyConfig,
    pub shortcuts: Shortcuts,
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
    "amoled",
];
const SCHEDULER_KEYS: &[&str] = &[
    "desired_retention",
    "auto_optimize",
    "params",
    "decay",
    "last_optimized",
    "reviews_since",
];

const STUDY_KEYS: &[&str] = &["leech_enabled"];

/// Answer keys lived in `[study]` before `[shortcuts]`. They move once, and a
/// config that still carries them is not warned about.
const MOVED_STUDY_KEYS: &[&str] =
    &["again", "hard", "good", "easy", "suspend", "bury"];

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
    let mut shortcuts = saved_shortcuts(root);
    migrate_moved_answer_keys(root, &mut shortcuts);
    Config {
        ui: section(root, "ui", UI_KEYS),
        scheduler: section(root, "scheduler", SCHEDULER_KEYS),
        sync: sync::section(root),
        study: section_with(root, "study", STUDY_KEYS, MOVED_STUDY_KEYS),
        shortcuts,
        backup: section(root, "backup", BACKUP_KEYS),
        defaults: section(root, "defaults", DEFAULTS_KEYS),
    }
}

/// Reads `[shortcuts]`, warning about an entry it cannot use.
fn saved_shortcuts(root: &toml::Table) -> Shortcuts {
    let Some(value) = root.get("shortcuts") else {
        return Shortcuts::default();
    };
    let Some(table) = value.as_table() else {
        warn("[shortcuts] must be a table; using defaults");
        return Shortcuts::default();
    };
    let mut shortcuts = Shortcuts::default();
    for (id, value) in table {
        let Some(key) = value.as_str() else {
            warn(&format!("shortcuts.{id} must be a string; ignoring"));
            continue;
        };
        if !shortcuts.insert(id, key) {
            warn(&format!(
                "shortcuts.{id} is over {MAX_KEY_CHARS} characters; ignoring"
            ));
        }
    }
    shortcuts
}

/// Moves the answer keys an older config kept in `[study]` into `[shortcuts]`.
fn migrate_moved_answer_keys(root: &toml::Table, shortcuts: &mut Shortcuts) {
    let Some(study) = root.get("study").and_then(toml::Value::as_table) else {
        return;
    };
    for id in MOVED_STUDY_KEYS {
        if shortcuts.get(id).is_some() {
            continue;
        }
        let Some(key) = study.get(*id).and_then(toml::Value::as_str) else {
            continue;
        };
        // A default never moved in practice, so storing it would mark the row
        // as changed and offer a reset for nothing.
        if key.trim() == moved_answer_default(id) {
            continue;
        }
        if shortcuts.insert(*id, key) {
            warn(&format!("study.{id} moved to [shortcuts] {id}; using it"));
        }
    }
}

/// The default an answer key had while it lived in `[study]`. The window owns
/// the action table, so the six that moved keep their defaults here.
fn moved_answer_default(id: &str) -> &'static str {
    match id {
        "again" => "1",
        "hard" => "2",
        "good" => "3",
        "easy" => "4",
        "suspend" => "@",
        _ => "-",
    }
}

fn section<T: DeserializeOwned + Default>(
    root: &toml::Table,
    name: &str,
    allowed: &[&str],
) -> T {
    section_with(root, name, allowed, &[])
}

#[expect(
    clippy::too_many_arguments,
    reason = "a section reads its name, allowed keys, and the keys it moved out"
)]
fn section_with<T: DeserializeOwned + Default>(
    root: &toml::Table,
    name: &str,
    allowed: &[&str],
    moved: &[&str],
) -> T {
    let Some(value) = root.get(name) else {
        return T::default();
    };
    section_value(value, name, allowed, moved)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a section value reads its name, allowed keys, and the keys it moved out"
)]
fn section_value<T: DeserializeOwned + Default>(
    value: &toml::Value,
    name: &str,
    allowed: &[&str],
    moved: &[&str],
) -> T {
    let Some(table) = value.as_table() else {
        warn(&format!("[{name}] must be a table; using defaults"));
        return T::default();
    };
    let mut cleaned = table.clone();
    cleaned.retain(|key, _| {
        if allowed.contains(&key) {
            true
        } else if moved.contains(&key) {
            false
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

/// Deserializes one field, warning and falling back when the value cannot be
/// read or `accepts` rejects it.
#[expect(
    clippy::too_many_arguments,
    clippy::unnecessary_wraps,
    reason = "serde field validators must return Result"
)]
fn checked<'de, D, T>(
    deserializer: D,
    key: &str,
    default: T,
    accepts: impl FnOnce(&T) -> bool,
) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    match T::deserialize(deserializer) {
        Ok(value) if accepts(&value) => Ok(value),
        _ => {
            invalid(key);
            Ok(default)
        }
    }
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
    #[test]
    fn the_shortcuts_table_keeps_valid_keys() {
        let too_long = "a".repeat(25);
        let config =
            parse(&format!("[shortcuts]\nagain = 'q'\nbury = '{too_long}'"));
        assert_eq!(config.shortcuts.get("again"), Some("q"));
        assert_eq!(config.shortcuts.get("bury"), None);
    }

    #[test]
    fn old_answer_keys_move_into_shortcuts() {
        let config = parse("[study]\nagain = 'q'\nleech_enabled = false");
        assert_eq!(config.shortcuts.get("again"), Some("q"));
        assert!(!config.study.leech_enabled);
    }

    #[test]
    fn a_default_old_answer_key_is_not_stored_again() {
        let config = parse("[study]\nagain = '1'\nbury = '-'");
        assert!(config.shortcuts.is_empty());
    }

    #[test]
    fn a_saved_shortcut_wins_over_an_old_answer_key() {
        let config = parse("[study]\nagain = 'q'\n[shortcuts]\nagain = 'w'");
        assert_eq!(config.shortcuts.get("again"), Some("w"));
    }
}
