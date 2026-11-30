//! Loads the shared config schema from disk.

#[cfg(feature = "desktop")]
pub use ranki_model::UiState;
use ranki_model::config::parse;
pub use ranki_model::{Config, DataPaths, Settings};
use std::cell::RefCell;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;

use crate::Cli;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliSyncOverrides {
    pub(crate) username: Option<String>,
    pub(crate) hkey_file: Option<PathBuf>,
}

thread_local! {
    static CLI_SYNC_OVERRIDES: RefCell<CliSyncOverrides> =
        RefCell::new(CliSyncOverrides::default())
}

pub fn cli_sync_overrides() -> CliSyncOverrides {
    CLI_SYNC_OVERRIDES.with(|slot| slot.borrow().clone())
}

fn set_cli_sync_overrides(overrides: CliSyncOverrides) {
    CLI_SYNC_OVERRIDES.with(|slot| *slot.borrow_mut() = overrides);
}

/// Reads the config file from an explicit directory or desktop defaults.
pub fn load() -> Config {
    config_file_path().map_or_else(Config::default, |path| read_config(&path))
}

/// Writes the shared config back after optimizer updates.
///
/// # Errors
/// Returns an error when the config file cannot be written or no path is set.
pub fn save(config: &Config) -> io::Result<()> {
    let path = config_file_path().ok_or_else(|| {
        io::Error::new(
            ErrorKind::NotFound,
            "cannot resolve the config path; set RANKI_CONFIG_DIR or HOME",
        )
    })?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = toml::to_string(config).map_err(io::Error::other)?;
    fs::write(path, text)
}

/// Copies resolved study settings into the config saved to `config.toml`.
#[must_use]
pub fn apply_study_settings(config: &mut Config, settings: &Settings) -> bool {
    let study = settings.study.clone();
    let changed = config.study != study;
    config.study = study;
    changed
}

/// Copies the settings the window owns into the config saved to `config.toml`.
///
/// Every `[ui]` value the window can change must be listed here. A value that
/// reaches `Settings` but not `Config` is dropped on the next launch, because
/// `config.toml` is the only place a window choice survives.
#[must_use]
pub fn apply_ui_settings(config: &mut Config, settings: &Settings) -> bool {
    let ui = ranki_model::UiConfig {
        theme: settings.theme,
        font_size: settings.font_size,
        review_batch_size: settings.review_batch_size,
        show_keyboard_hints: settings.show_keyboard_hints,
        reduce_motion: settings.reduce_motion,
        math_syntax: settings.math_syntax,
    };
    let changed = config.ui != ui;
    config.ui = ui;
    changed
}

#[cfg(feature = "desktop")]
/// Reads the GUI's layout state from `ui-state.toml` beside the config file.
pub fn load_ui_state() -> UiState {
    config_file_path()
        .map_or_else(UiState::default, |path| read_ui_state(&path))
}

#[cfg(feature = "desktop")]
/// Writes GUI layout state without touching the declarative config file.
pub fn save_ui_state(state: &UiState) -> io::Result<()> {
    let path = config_file_path().ok_or_else(|| {
        io::Error::new(
            ErrorKind::NotFound,
            "cannot resolve the config path; set RANKI_CONFIG_DIR or HOME",
        )
    })?;
    write_ui_state(&path, state)
}

#[cfg(feature = "desktop")]
fn read_ui_state(config: &Path) -> UiState {
    let path = ui_state_path(config);
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_else(|error| {
            eprintln!(
                "ranki: ui state: cannot read {}: {error}",
                path.display()
            );
            UiState::default()
        }),
        Err(error) if error.kind() == ErrorKind::NotFound => UiState::default(),
        Err(error) => {
            eprintln!(
                "ranki: ui state: cannot read {}: {error}",
                path.display()
            );
            UiState::default()
        }
    }
}

#[cfg(feature = "desktop")]
fn write_ui_state(config: &Path, state: &UiState) -> io::Result<()> {
    let path = ui_state_path(config);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, toml::to_string(state).map_err(io::Error::other)?)
}

#[cfg(feature = "desktop")]
fn ui_state_path(config: &Path) -> PathBuf {
    config.with_file_name("ui-state.toml")
}

/// Resolves the config file from an explicit directory or desktop defaults.
#[must_use]
pub fn config_path(
    config_dir: Option<&OsStr>,
    xdg: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    config_dir
        .filter(|value| !value.is_empty())
        .map(|dir| PathBuf::from(dir).join("config.toml"))
        .or_else(|| {
            xdg.filter(|value| !value.is_empty())
                .map(|dir| PathBuf::from(dir).join("ranki/config.toml"))
        })
        .or_else(|| {
            home.filter(|value| !value.is_empty())
                .map(|dir| PathBuf::from(dir).join(".config/ranki/config.toml"))
        })
}

fn config_file_path() -> Option<PathBuf> {
    config_path(
        env::var_os("RANKI_CONFIG_DIR").as_deref(),
        env::var_os("XDG_CONFIG_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
    )
}

/// Resolves Ranki's data directory from an explicit value or desktop defaults.
#[must_use]
pub fn data_dir_path(
    data_dir: Option<&OsStr>,
    xdg: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    data_dir
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            xdg.filter(|value| !value.is_empty())
                .map(|dir| PathBuf::from(dir).join("ranki"))
        })
        .or_else(|| {
            home.filter(|value| !value.is_empty())
                .map(|dir| PathBuf::from(dir).join(".local/share/ranki"))
        })
}
fn read_config(path: &Path) -> Config {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == ErrorKind::NotFound => Config::default(),
        Err(error) => {
            eprintln!("ranki: config: cannot read {}: {error}", path.display());
            Config::default()
        }
    }
}

/// Resolves CLI sync flags over the config file.
#[must_use]
pub fn resolve_settings(
    cli: &Cli,
    config: &Config,
    paths: DataPaths,
) -> Settings {
    let mut settings = Settings::resolve(config, paths);
    let overrides = CliSyncOverrides {
        username: cli.sync_username.clone(),
        hkey_file: cli.sync_hkey_file.clone(),
    };
    if cli.sync {
        settings.sync.enabled = true;
    }
    if cli.no_sync {
        settings.sync.enabled = false;
    }
    if cli.sync_auto {
        settings.sync.auto = true;
    }
    if cli.no_sync_auto {
        settings.sync.auto = false;
    }
    if let Some(username) = &overrides.username {
        settings.sync.username = Some(username.clone());
    }
    if let Some(path) = &overrides.hkey_file {
        settings.sync.hkey_file = Some(path.clone());
    }
    set_cli_sync_overrides(overrides);
    settings
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    #[cfg(feature = "desktop")]
    use std::fs;
    use std::path::Path;

    use clap::Parser;

    #[cfg(feature = "desktop")]
    use super::UiState;
    use super::{
        Config, DataPaths, Settings, apply_study_settings,
        apply_ui_settings, config_path, data_dir_path, resolve_settings,
    };
    use crate::Cli;

    fn cli(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn config_path_prefers_an_explicit_directory() {
        let path = config_path(
            Some(OsStr::new("/app-config")),
            Some(OsStr::new("/tmp/xdg")),
            Some(OsStr::new("/home/user")),
        );
        assert_eq!(path.as_deref(), Some(Path::new("/app-config/config.toml")));
    }

    #[test]
    fn config_path_prefers_xdg_config_home() {
        let path = config_path(
            None,
            Some(OsStr::new("/tmp/xdg")),
            Some(OsStr::new("/home/user")),
        );
        assert_eq!(
            path.as_deref(),
            Some(Path::new("/tmp/xdg/ranki/config.toml"))
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn ui_state_lives_beside_config_and_survives_reload() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = dir.path().join("ranki/config.toml");
        assert_eq!(
            super::ui_state_path(&config),
            dir.path().join("ranki/ui-state.toml")
        );
        let state = UiState {
            view: ranki_model::UiView::Browse,
            nav_width: Some(140.0),
            expanded_decks: vec![String::from("Topic")],
            ..UiState::default()
        };
        super::write_ui_state(&config, &state).expect("write ui state");
        assert_eq!(super::read_ui_state(&config), state);
        fs::write(super::ui_state_path(&config), "view = 'nope'")
            .expect("write invalid ui state");
        assert_eq!(super::read_ui_state(&config), UiState::default());
    }

    #[test]
    fn config_path_falls_back_to_home() {
        let path = config_path(None, None, Some(OsStr::new("/home/user")));
        assert_eq!(
            path.as_deref(),
            Some(Path::new("/home/user/.config/ranki/config.toml"))
        );
        assert_eq!(config_path(None, None, None), None);
    }

    #[test]
    fn data_path_prefers_an_explicit_directory() {
        let path = data_dir_path(
            Some(OsStr::new("/app-data")),
            Some(OsStr::new("/data")),
            Some(OsStr::new("/home/user")),
        );
        assert_eq!(path.as_deref(), Some(Path::new("/app-data")));
    }

    #[test]
    fn data_path_prefers_xdg_data_home() {
        let path = data_dir_path(
            None,
            Some(OsStr::new("/data")),
            Some(OsStr::new("/home/user")),
        );
        assert_eq!(path.as_deref(), Some(Path::new("/data/ranki")));
    }

    #[test]
    fn data_path_falls_back_to_home() {
        let path = data_dir_path(None, None, Some(OsStr::new("/home/user")));
        assert_eq!(
            path.as_deref(),
            Some(Path::new("/home/user/.local/share/ranki"))
        );
        assert_eq!(data_dir_path(None, None, None), None);
    }

    #[test]
    fn resolved_settings_keep_app_owned_paths() {
        let paths = DataPaths::new("/data/ranki");
        let settings = resolve_settings(
            &cli(&["ranki", "mcp"]),
            &Config::default(),
            paths.clone(),
        );
        assert_eq!(settings.paths, paths);
    }
    #[test]
    fn sync_cli_flags_override_config() {
        let mut config = Config::default();
        config.sync.enabled = true;
        config.sync.auto_sync = true;
        config.sync.username = Some(String::from("config-user"));
        let settings = resolve_settings(
            &cli(&[
                "ranki",
                "--no-sync",
                "--sync-username",
                "cli-user",
                "--sync-hkey-file",
                "/keys/ranki",
                "decks",
            ]),
            &config,
            DataPaths::default(),
        );
        assert!(!settings.sync.enabled);
        assert!(settings.sync.auto);
        assert_eq!(settings.sync.username.as_deref(), Some("cli-user"));
        assert_eq!(
            settings.sync.hkey_file.as_deref(),
            Some(Path::new("/keys/ranki"))
        );

        let settings = resolve_settings(
            &cli(&["ranki", "--sync", "--no-sync-auto", "decks"]),
            &config,
            DataPaths::default(),
        );
        assert!(settings.sync.enabled);
        assert!(!settings.sync.auto);
    }

    #[test]
    fn sync_cli_overrides_are_tracked_for_sync() {
        let mut config = Config::default();
        config.sync.username = Some(String::from("config-user"));
        config.sync.key_file = Some(String::from("/keys/config"));

        let settings = resolve_settings(
            &cli(&[
                "ranki",
                "--sync-username",
                "cli-user",
                "--sync-hkey-file",
                "/keys/cli",
                "decks",
            ]),
            &config,
            DataPaths::default(),
        );
        let overrides = super::cli_sync_overrides();
        assert_eq!(overrides.username.as_deref(), Some("cli-user"));
        assert_eq!(
            overrides.hkey_file.as_deref(),
            Some(Path::new("/keys/cli"))
        );
        assert_eq!(settings.sync.username.as_deref(), Some("cli-user"));

        let settings = resolve_settings(
            &cli(&["ranki", "decks"]),
            &config,
            DataPaths::default(),
        );
        assert_eq!(settings.sync.username.as_deref(), Some("config-user"));
        assert_eq!(
            super::cli_sync_overrides(),
            super::CliSyncOverrides::default()
        );
    }

    #[test]
    fn study_settings_are_written_into_config() {
        let mut config = Config::default();
        let mut settings = Settings::default();
        settings.study.leech_enabled = false;
        settings.study.again = String::from("a");
        settings.study.hard = String::from("h");
        settings.study.good = String::from("g");
        settings.study.easy = String::from("e");

        assert!(apply_study_settings(&mut config, &settings));
        assert_eq!(config.study, settings.study);
        assert!(!apply_study_settings(&mut config, &settings));
    }
    #[test]
    fn cli_flags_win_over_saved_ui_choices() {
        let saved = UiState {
            sync_auto: Some(true),
            ..UiState::default()
        };
        let mut config = Config::default();
        saved.apply_to_config(&mut config);
        assert!(config.sync.auto_sync);

        let cli = cli(&["ranki", "--no-sync-auto"]);
        let settings = resolve_settings(&cli, &config, DataPaths::default());
        assert!(!settings.sync.auto);
    }

    #[test]
    fn ui_settings_are_written_into_config() {
        let mut config = Config::default();
        let settings = Settings {
            theme: ranki_model::ThemeChoice::Light,
            reduce_motion: Some(false),
            math_syntax: ranki_model::MathSyntax::Typst,
            ..Settings::default()
        };

        assert!(apply_ui_settings(&mut config, &settings));
        assert_eq!(config.ui.theme, ranki_model::ThemeChoice::Light);
        assert_eq!(config.ui.reduce_motion, Some(false));
        assert_eq!(config.ui.math_syntax, ranki_model::MathSyntax::Typst);
        assert!(!apply_ui_settings(&mut config, &settings));
    }

    #[test]
    fn saved_config_keeps_the_math_syntax_after_a_reload() {
        let mut config = Config::default();
        let settings = Settings {
            math_syntax: ranki_model::MathSyntax::Typst,
            ..Settings::default()
        };
        assert!(apply_ui_settings(&mut config, &settings));
        let text = toml::to_string(&config).expect("serialize config");
        assert_eq!(
            ranki_model::config::parse(&text).ui.math_syntax,
            ranki_model::MathSyntax::Typst
        );
    }
}
