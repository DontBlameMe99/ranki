//! Resolved settings: `config.toml` merged with CLI flags and defaults.

use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

use super::BackupConfig;
use super::Config;
use super::MathSyntax;
use super::ThemeChoice;
use super::UiConfig;
use super::UiState;
use super::shortcuts::Shortcuts;
use super::study::StudyConfig;
use super::sync::SyncSettings;

/// Files owned by Ranki inside one application data directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPaths {
    pub collection: PathBuf,
    pub media_dir: PathBuf,
    pub sync_state: PathBuf,
}

impl DataPaths {
    /// Builds Ranki's storage layout under an app-supplied data directory.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let root = data_dir.into();
        Self {
            collection: root.join("collection.anki2"),
            media_dir: root.join("collection.media"),
            sync_state: root.join("ranki-sync.json"),
        }
    }
}

impl Default for DataPaths {
    fn default() -> Self {
        Self::new(PathBuf::new())
    }
}
/// Settings after CLI flags, config, and defaults are merged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "settings mirror independently toggled CLI and sync options"
)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub paths: DataPaths,
    /// Legacy benchmark fields. The benchmark harness is shared with older
    /// commits, so these stay for the performance workflow. Production code
    /// uses `paths`.
    pub collection: PathBuf,
    pub media_dir: PathBuf,
    pub theme: ThemeChoice,
    pub font_size: f32,
    pub review_batch_size: usize,
    pub show_keyboard_hints: bool,
    /// `Some(true)` turns the app's animations off, `Some(false)` plays them,
    /// and `None` follows the desktop's reduce motion preference.
    pub reduce_motion: Option<bool>,
    /// Math markup accepted from the editor and command line.
    pub math_syntax: MathSyntax,
    /// Whether the dark appearance paints a true black page, for OLED screens.
    pub amoled: bool,
    pub desired_retention: f32,
    pub auto_optimize: bool,
    pub fsrs_params: Vec<f32>,
    pub fsrs_decay: f32,
    pub last_optimized: u32,
    pub reviews_since: u32,
    pub sync: SyncSettings,
    pub study: StudyConfig,
    pub shortcuts: Shortcuts,
    pub backup: BackupConfig,
    pub ui_state: UiState,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            paths: DataPaths::default(),
            collection: PathBuf::new(),
            media_dir: PathBuf::new(),
            theme: ThemeChoice::System,
            font_size: 16.0,
            review_batch_size: 20,
            show_keyboard_hints: true,
            reduce_motion: None,
            math_syntax: MathSyntax::Latex,
            amoled: false,
            desired_retention: 0.9,
            auto_optimize: true,
            fsrs_params: Vec::new(),
            fsrs_decay: 0.1542,
            last_optimized: 0,
            reviews_since: 0,
            sync: SyncSettings::default(),
            study: StudyConfig::default(),
            shortcuts: Shortcuts::default(),
            backup: BackupConfig::default(),
            ui_state: UiState::default(),
        }
    }
}
impl Settings {
    /// Resolves preferences while keeping storage paths app-owned.
    #[must_use]
    pub fn resolve(config: &Config, paths: DataPaths) -> Self {
        Self {
            paths,
            collection: PathBuf::new(),
            media_dir: PathBuf::new(),
            theme: config.ui.theme,
            font_size: config.ui.font_size,
            review_batch_size: config.ui.review_batch_size,
            show_keyboard_hints: config.ui.show_keyboard_hints,
            reduce_motion: config.ui.reduce_motion,
            math_syntax: config.ui.math_syntax,
            amoled: config.ui.amoled,
            desired_retention: config.scheduler.desired_retention,
            auto_optimize: config.scheduler.auto_optimize,
            fsrs_params: config.scheduler.params.clone(),
            fsrs_decay: config.scheduler.decay,
            last_optimized: config.scheduler.last_optimized,
            reviews_since: config.scheduler.reviews_since,
            sync: SyncSettings {
                enabled: config.sync.enabled,
                auto: config.sync.auto_sync,
                username: config.sync.username.clone(),
                hkey_file: config.sync.key_file.as_ref().map(PathBuf::from),
                retries: config.sync.retries,
                backoff_ms: config.sync.backoff_ms,
            },
            study: config.study.clone(),
            shortcuts: config.shortcuts.clone(),
            backup: config.backup.clone(),
            ui_state: UiState::default(),
        }
    }
}
/// Copies the window's `[ui]` values into the config saved to `config.toml`.
///
/// Every `[ui]` value the window can change must be listed here. A value that
/// reaches [`Settings`] but not [`Config`] is dropped on the next launch,
/// because `config.toml` is the only place a window choice survives.
#[must_use]
pub fn apply_ui_settings(config: &mut Config, settings: &Settings) -> bool {
    let ui = UiConfig {
        theme: settings.theme,
        font_size: settings.font_size,
        review_batch_size: settings.review_batch_size,
        show_keyboard_hints: settings.show_keyboard_hints,
        reduce_motion: settings.reduce_motion,
        math_syntax: settings.math_syntax,
        amoled: settings.amoled,
    };
    let changed = config.ui != ui;
    config.ui = ui;
    changed
}

/// Copies the window's shortcut overrides into the config saved to
/// `config.toml`.
#[must_use]
pub fn apply_shortcuts_settings(
    config: &mut Config,
    settings: &Settings,
) -> bool {
    let changed = config.shortcuts != settings.shortcuts;
    config.shortcuts.clone_from(&settings.shortcuts);
    changed
}
#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{DataPaths, Settings};
    use crate::config::Config;

    #[test]
    fn resolution_uses_only_app_owned_paths() {
        let paths = DataPaths::new("/data/ranki");
        let settings = Settings::resolve(&Config::default(), paths.clone());
        assert_eq!(settings.paths, paths);
        assert_eq!(
            settings.paths.collection,
            Path::new("/data/ranki/collection.anki2")
        );
        assert_eq!(
            settings.paths.media_dir,
            Path::new("/data/ranki/collection.media")
        );
        assert_eq!(
            settings.paths.sync_state,
            Path::new("/data/ranki/ranki-sync.json")
        );
    }

    #[test]
    fn resolution_carries_sync_and_optimizer_fields() {
        let mut config = Config::default();
        config.sync.enabled = true;
        config.sync.auto_sync = false;
        config.sync.username = Some(String::from("alice"));
        config.sync.retries = 1;
        config.scheduler.auto_optimize = false;
        config.scheduler.params = vec![0.2; 21];
        config.scheduler.decay = 0.3;
        config.scheduler.last_optimized = 12;
        config.scheduler.reviews_since = 9;
        let settings = Settings::resolve(&config, DataPaths::default());
        assert!(settings.sync.enabled);
        assert!(!settings.sync.auto);
        assert_eq!(settings.sync.username.as_deref(), Some("alice"));
        assert_eq!(settings.sync.retries, 1);
        assert!(!settings.auto_optimize);
        assert_eq!(settings.fsrs_params, vec![0.2; 21]);
        assert_eq!(settings.fsrs_decay, 0.3);
        assert_eq!(settings.last_optimized, 12);
        assert_eq!(settings.reviews_since, 9);
    }

    #[test]
    fn resolution_copies_study_and_shortcut_settings() {
        let mut config = Config::default();
        config.study.leech_enabled = false;
        config.shortcuts.insert("again", "a");
        config.shortcuts.insert("browse", "w");
        let settings = Settings::resolve(&config, DataPaths::default());
        assert_eq!(settings.study, config.study);
        assert_eq!(settings.shortcuts, config.shortcuts);
    }

    #[test]
    fn resolution_copies_backup_settings() {
        let mut config = Config::default();
        config.backup.enabled = false;
        config.backup.keep = 3;
        let settings = Settings::resolve(&config, DataPaths::default());
        assert_eq!(settings.backup, config.backup);
    }
}
