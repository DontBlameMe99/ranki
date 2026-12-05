//! Loads the shared config schema from disk.

use ranki_model::Store;
#[cfg(feature = "desktop")]
pub use ranki_model::UiState;
#[cfg(feature = "desktop")]
pub use ranki_model::config::apply_shortcuts_settings;
#[cfg(feature = "desktop")]
pub use ranki_model::config::apply_ui_settings;
use ranki_model::config::parse;
pub use ranki_model::{Config, DataPaths, DefaultsConfig, Settings};
use std::cell::RefCell;
use std::env;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;

use crate::CliResult;
use crate::cli::Cli;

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

/// Copies `[defaults]` into a collection Ranki just created.
///
/// An existing collection keeps what it stores, because that copy is the one
/// `AnkiWeb` and packages carry. Stock values are already in a new collection,
/// so they write nothing.
pub fn apply_defaults(
    collection: &mut ranki_storage::Collection,
    defaults: &DefaultsConfig,
) -> CliResult<()> {
    let stock = DefaultsConfig::default();
    if defaults.rollover != stock.rollover {
        collection.set_rollover(defaults.rollover)?;
    }
    if defaults.new_per_day != stock.new_per_day
        || defaults.reviews_per_day != stock.reviews_per_day
    {
        let mut presets = collection.deck_presets()?;
        for preset in &mut presets {
            preset.new_per_day = defaults.new_per_day;
            preset.reviews_per_day = defaults.reviews_per_day;
            collection.write_preset(preset)?;
        }
    }
    Ok(())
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
    write_toml(&config_file_path_or_err()?, config)
}

#[cfg(feature = "desktop")]
/// Copies resolved study settings into the config saved to `config.toml`.
#[must_use]
pub fn apply_study_settings(config: &mut Config, settings: &Settings) -> bool {
    let study = settings.study.clone();
    let changed = config.study != study;
    config.study = study;
    changed
}

/// Copies the optimizer's scheduler state into resolved settings.
///
/// The scheduler is built from these fields, so a session that runs a pass at
/// startup schedules with the weights it just fitted.
pub fn apply_scheduler_settings(settings: &mut Settings, config: &Config) {
    settings.fsrs_params.clone_from(&config.scheduler.params);
    settings.fsrs_decay = config.scheduler.decay;
}

#[cfg(feature = "desktop")]
/// Copies the backup settings into the config saved to `config.toml`.
#[must_use]
pub fn apply_backup_settings(config: &mut Config, settings: &Settings) -> bool {
    let backup = settings.backup.clone();
    let changed = config.backup != backup;
    config.backup = backup;
    changed
}

#[cfg(feature = "desktop")]
/// Reads the GUI's layout state from `ui-state.json` in the cache directory.
pub fn load_ui_state() -> UiState {
    cache_dir().map_or_else(UiState::default, |dir| read_ui_state(&dir))
}

#[cfg(feature = "desktop")]
/// Writes GUI layout state without touching the declarative config file.
///
/// A cache directory that cannot be resolved skips the write rather than
/// failing: the window keeps running and starts from default state next time,
/// and a save that only touches `config.toml` still reports success.
///
/// # Errors
/// Returns an error when the state file cannot be written.
pub fn save_ui_state(state: &UiState) -> io::Result<()> {
    let Some(dir) = cache_dir() else {
        return Ok(());
    };
    write_ui_state(&dir, state)
}

#[cfg(feature = "desktop")]
fn read_ui_state(dir: &Path) -> UiState {
    let path = ui_state_path(dir);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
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
fn write_ui_state(dir: &Path, state: &UiState) -> io::Result<()> {
    let mut text =
        serde_json::to_string_pretty(state).map_err(io::Error::other)?;
    text.push('\n');
    fs::create_dir_all(dir)?;
    fs::write(ui_state_path(dir), text)
}

#[cfg(feature = "desktop")]
fn ui_state_path(dir: &Path) -> PathBuf {
    dir.join("ui-state.json")
}

/// The desktop platform whose directory conventions Ranki follows.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "each target constructs one variant")
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Linux,
    MacOs,
    Windows,
}

#[cfg(windows)]
const PLATFORM: Platform = Platform::Windows;
#[cfg(target_os = "macos")]
const PLATFORM: Platform = Platform::MacOs;
#[cfg(not(any(windows, target_os = "macos")))]
const PLATFORM: Platform = Platform::Linux;

/// The roots Ranki resolves its directories from, one per kind.
///
/// Each root is that kind's variable for the running platform: the XDG one on
/// Linux and macOS, and `APPDATA` or `LOCALAPPDATA` on Windows.
struct Dirs {
    platform: Platform,
    config_root: Option<OsString>,
    data_root: Option<OsString>,
    #[cfg(feature = "desktop")]
    cache_root: Option<OsString>,
    home: Option<OsString>,
}

impl Dirs {
    fn from_env() -> Self {
        Self {
            platform: PLATFORM,
            config_root: platform_var("XDG_CONFIG_HOME", "APPDATA"),
            data_root: platform_var("XDG_DATA_HOME", "LOCALAPPDATA"),
            #[cfg(feature = "desktop")]
            cache_root: platform_var("XDG_CACHE_HOME", "LOCALAPPDATA"),
            home: env_dir("HOME"),
        }
    }
}

/// Reads a directory variable, treating an empty value as unset.
fn env_dir(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

/// Reads the XDG variable on Linux and macOS and the Windows one on Windows, so
/// a variable meant for another platform never redirects a directory.
fn platform_var(xdg: &str, windows: &str) -> Option<OsString> {
    env_dir(if cfg!(windows) { windows } else { xdg })
}

/// Treats an empty variable as unset, as the XDG spec requires.
fn non_empty(value: Option<&OsStr>) -> Option<&OsStr> {
    value.filter(|text| !text.is_empty())
}

fn explicit_dir(value: Option<&OsStr>) -> Option<PathBuf> {
    non_empty(value).map(PathBuf::from)
}

/// Joins the platform suffix onto the first root that carries a value.
fn first_root(roots: &[(Option<&OsStr>, &str)]) -> Option<PathBuf> {
    roots.iter().find_map(|(root, suffix)| {
        non_empty(*root).map(|value| PathBuf::from(value).join(suffix))
    })
}

fn config_base(dirs: &Dirs) -> Option<PathBuf> {
    let root = dirs.config_root.as_deref();
    let home = dirs.home.as_deref();
    match dirs.platform {
        Platform::Linux => {
            first_root(&[(root, "ranki"), (home, ".config/ranki")])
        }
        Platform::MacOs => first_root(&[
            (root, "ranki"),
            (home, "Library/Application Support/ranki"),
        ]),
        Platform::Windows => first_root(&[(root, "ranki")]),
    }
}

fn data_base(dirs: &Dirs) -> Option<PathBuf> {
    let root = dirs.data_root.as_deref();
    let home = dirs.home.as_deref();
    match dirs.platform {
        Platform::Linux => {
            first_root(&[(root, "ranki"), (home, ".local/share/ranki")])
        }
        Platform::MacOs => first_root(&[
            (root, "ranki"),
            (home, "Library/Application Support/ranki"),
        ]),
        Platform::Windows => first_root(&[(root, "ranki")]),
    }
}

#[cfg(feature = "desktop")]
fn cache_base(dirs: &Dirs) -> Option<PathBuf> {
    let root = dirs.cache_root.as_deref();
    let home = dirs.home.as_deref();
    match dirs.platform {
        Platform::Linux => {
            first_root(&[(root, "ranki"), (home, ".cache/ranki")])
        }
        Platform::MacOs => {
            first_root(&[(root, "ranki"), (home, "Library/Caches/ranki")])
        }
        Platform::Windows => first_root(&[(root, "ranki")]),
    }
}

/// Resolves the cache directory from an explicit value or platform defaults.
#[cfg(feature = "desktop")]
#[must_use]
fn cache_dir_path(dirs: &Dirs, cache_dir: Option<&OsStr>) -> Option<PathBuf> {
    explicit_dir(cache_dir).or_else(|| cache_base(dirs))
}

#[cfg(feature = "desktop")]
fn cache_dir() -> Option<PathBuf> {
    cache_dir_path(&Dirs::from_env(), env::var_os("RANKI_CACHE_DIR").as_deref())
}

/// Reads a file that may be absent, reporting only real I/O failures.
fn read_text(path: &Path, label: &str) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) => {
            if error.kind() != ErrorKind::NotFound {
                eprintln!(
                    "ranki: {label}: cannot read {}: {error}",
                    path.display()
                );
            }
            None
        }
    }
}

fn write_toml<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = toml::to_string(value).map_err(io::Error::other)?;
    fs::write(path, text)
}

/// Resolves the config file from an explicit directory or platform defaults.
#[must_use]
fn config_path(dirs: &Dirs, config_dir: Option<&OsStr>) -> Option<PathBuf> {
    explicit_dir(config_dir)
        .or_else(|| config_base(dirs))
        .map(|dir| dir.join("config.toml"))
}

fn config_file_path() -> Option<PathBuf> {
    config_path(
        &Dirs::from_env(),
        env::var_os("RANKI_CONFIG_DIR").as_deref(),
    )
}

fn config_file_path_or_err() -> io::Result<PathBuf> {
    config_file_path().ok_or_else(|| {
        io::Error::new(
            ErrorKind::NotFound,
            "cannot resolve the config path; set RANKI_CONFIG_DIR",
        )
    })
}

/// Resolves Ranki's data directory from an explicit value or platform
/// defaults.
#[must_use]
fn data_dir_path(dirs: &Dirs, data_dir: Option<&OsStr>) -> Option<PathBuf> {
    explicit_dir(data_dir).or_else(|| data_base(dirs))
}

/// Resolves Ranki's data directory from the environment.
#[must_use]
pub fn data_dir() -> Option<PathBuf> {
    data_dir_path(&Dirs::from_env(), env::var_os("RANKI_DATA_DIR").as_deref())
}
fn read_config(path: &Path) -> Config {
    read_text(path, "config").map_or_else(Config::default, |text| parse(&text))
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
    use std::ffi::OsString;
    #[cfg(feature = "desktop")]
    use std::fs;
    use std::path::Path;

    use clap::Parser;

    #[cfg(feature = "desktop")]
    use super::UiState;
    use ranki_model::{MathSyntax, ThemeChoice};

    #[cfg(feature = "desktop")]
    use super::apply_backup_settings;
    #[cfg(feature = "desktop")]
    use super::apply_shortcuts_settings;
    #[cfg(feature = "desktop")]
    use super::apply_study_settings;
    #[cfg(feature = "desktop")]
    use super::cache_dir_path;
    use super::{
        Config, DataPaths, Dirs, Platform, Settings, config_path,
        data_dir_path, resolve_settings,
    };
    use crate::cli::Cli;
    use ranki_model::config::apply_ui_settings;
    use ranki_model::config::parse as parse_config;

    fn cli(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{error}"))
    }

    fn dirs(platform: Platform) -> Dirs {
        Dirs {
            platform,
            config_root: None,
            data_root: None,
            #[cfg(feature = "desktop")]
            cache_root: None,
            home: None,
        }
    }

    #[test]
    fn config_path_prefers_an_explicit_directory() {
        let path = config_path(
            &dirs(Platform::Linux),
            Some(OsStr::new("/app-config")),
        );
        assert_eq!(path.as_deref(), Some(Path::new("/app-config/config.toml")));
    }

    #[test]
    fn config_path_prefers_xdg_config_home() {
        let env = Dirs {
            config_root: Some(OsString::from("/tmp/xdg")),
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Linux)
        };
        assert_eq!(
            config_path(&env, None).as_deref(),
            Some(Path::new("/tmp/xdg/ranki/config.toml"))
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn cache_dir_prefers_an_explicit_directory() {
        let path = cache_dir_path(
            &dirs(Platform::Linux),
            Some(OsStr::new("/app-cache")),
        );
        assert_eq!(path.as_deref(), Some(Path::new("/app-cache")));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn cache_dir_prefers_xdg_cache_home() {
        let env = Dirs {
            cache_root: Some(OsString::from("/tmp/xdg-cache")),
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Linux)
        };
        assert_eq!(
            cache_dir_path(&env, None).as_deref(),
            Some(Path::new("/tmp/xdg-cache/ranki"))
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn cache_dir_falls_back_to_home() {
        let env = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Linux)
        };
        assert_eq!(
            cache_dir_path(&env, None).as_deref(),
            Some(Path::new("/home/user/.cache/ranki"))
        );
        assert_eq!(cache_dir_path(&dirs(Platform::Linux), None), None);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn cache_dir_follows_the_platform() {
        let macos = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::MacOs)
        };
        assert_eq!(
            cache_dir_path(&macos, None).as_deref(),
            Some(Path::new("/home/user/Library/Caches/ranki"))
        );
        let windows = Dirs {
            cache_root: Some(OsString::from("C:/Users/user/AppData/Local")),
            ..dirs(Platform::Windows)
        };
        assert_eq!(
            cache_dir_path(&windows, None).as_deref(),
            Some(Path::new("C:/Users/user/AppData/Local/ranki"))
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn ui_state_is_json_in_the_cache_dir_and_survives_reload() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache_dir = dir.path().join("cache/ranki");
        assert_eq!(
            super::ui_state_path(&cache_dir),
            cache_dir.join("ui-state.json")
        );
        let state = UiState {
            view: ranki_model::UiView::Browse,
            nav_width: Some(140.0),
            expanded_decks: vec![String::from("Topic")],
            ..UiState::default()
        };
        super::write_ui_state(&cache_dir, &state).expect("write ui state");
        assert_eq!(super::read_ui_state(&cache_dir), state);
        let text = fs::read_to_string(super::ui_state_path(&cache_dir))
            .expect("read ui state");
        assert!(text.starts_with('{'), "{text}");
        fs::write(super::ui_state_path(&cache_dir), "{\"view\":\"nope\"}")
            .expect("write invalid ui state");
        assert_eq!(super::read_ui_state(&cache_dir), UiState::default());
    }

    #[test]
    fn config_path_falls_back_to_home() {
        let env = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Linux)
        };
        assert_eq!(
            config_path(&env, None).as_deref(),
            Some(Path::new("/home/user/.config/ranki/config.toml"))
        );
        assert_eq!(config_path(&dirs(Platform::Linux), None), None);
    }

    #[test]
    fn config_path_follows_the_platform() {
        let macos = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::MacOs)
        };
        assert_eq!(
            config_path(&macos, None).as_deref(),
            Some(Path::new(
                "/home/user/Library/Application Support/ranki/config.toml"
            ))
        );
        let windows = Dirs {
            config_root: Some(OsString::from("C:/Users/user/AppData/Roaming")),
            ..dirs(Platform::Windows)
        };
        assert_eq!(
            config_path(&windows, None).as_deref(),
            Some(Path::new("C:/Users/user/AppData/Roaming/ranki/config.toml"))
        );
    }

    #[test]
    fn data_path_prefers_an_explicit_directory() {
        let path = data_dir_path(
            &dirs(Platform::Linux),
            Some(OsStr::new("/app-data")),
        );
        assert_eq!(path.as_deref(), Some(Path::new("/app-data")));
    }

    #[test]
    fn data_path_takes_xdg_before_the_macos_default() {
        let macos = Dirs {
            data_root: Some(OsString::from("/mac-data")),
            home: Some(OsString::from("/Users/user")),
            ..dirs(Platform::MacOs)
        };
        assert_eq!(
            data_dir_path(&macos, None).as_deref(),
            Some(Path::new("/mac-data/ranki"))
        );
    }

    #[test]
    fn data_path_prefers_xdg_data_home() {
        let env = Dirs {
            data_root: Some(OsString::from("/data")),
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Linux)
        };
        assert_eq!(
            data_dir_path(&env, None).as_deref(),
            Some(Path::new("/data/ranki"))
        );
    }

    #[test]
    fn data_path_falls_back_to_home() {
        let env = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Linux)
        };
        assert_eq!(
            data_dir_path(&env, None).as_deref(),
            Some(Path::new("/home/user/.local/share/ranki"))
        );
        assert_eq!(data_dir_path(&dirs(Platform::Linux), None), None);
    }

    #[test]
    fn data_path_follows_the_platform() {
        let macos = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::MacOs)
        };
        assert_eq!(
            data_dir_path(&macos, None).as_deref(),
            Some(Path::new("/home/user/Library/Application Support/ranki"))
        );
        let windows = Dirs {
            data_root: Some(OsString::from("C:/Users/user/AppData/Local")),
            ..dirs(Platform::Windows)
        };
        assert_eq!(
            data_dir_path(&windows, None).as_deref(),
            Some(Path::new("C:/Users/user/AppData/Local/ranki"))
        );
        let windows_home = Dirs {
            home: Some(OsString::from("/home/user")),
            ..dirs(Platform::Windows)
        };
        assert_eq!(data_dir_path(&windows_home, None), None);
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

    #[cfg(feature = "desktop")]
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
    fn scheduler_settings_follow_the_optimizer() {
        let mut config = Config::default();
        config.scheduler.params = vec![0.5; 21];
        config.scheduler.decay = 0.3;
        let mut settings = Settings::resolve(&config, DataPaths::default());
        settings.fsrs_params.clear();
        settings.fsrs_decay = 0.5;

        super::apply_scheduler_settings(&mut settings, &config);

        assert_eq!(settings.fsrs_params, config.scheduler.params);
        assert!((settings.fsrs_decay - 0.3).abs() < 1e-6);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn study_settings_are_written_into_config() {
        let mut config = Config::default();
        let mut settings = Settings::default();
        settings.study.leech_enabled = false;
        settings.shortcuts.insert("again", "a");
        settings.shortcuts.insert("browse", "w");

        assert!(apply_study_settings(&mut config, &settings));
        assert_eq!(config.study, settings.study);
        assert!(!apply_study_settings(&mut config, &settings));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn shortcut_overrides_are_written_into_config() {
        let mut config = Config::default();
        let mut settings = Settings::default();
        settings.shortcuts.insert("again", "q");

        assert!(apply_shortcuts_settings(&mut config, &settings));
        assert_eq!(config.shortcuts, settings.shortcuts);
        assert!(!apply_shortcuts_settings(&mut config, &settings));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn backup_settings_are_written_into_config() {
        let mut config = Config::default();
        let mut settings = Settings::default();
        settings.backup.enabled = false;
        settings.backup.keep = 4;

        assert!(apply_backup_settings(&mut config, &settings));
        assert_eq!(config.backup, settings.backup);
        assert!(!apply_backup_settings(&mut config, &settings));
    }
    #[test]
    fn cli_flags_win_over_configured_auto_sync() {
        let mut config = Config::default();
        config.sync.auto_sync = true;

        let cli = cli(&["ranki", "--no-sync-auto"]);
        let settings = resolve_settings(&cli, &config, DataPaths::default());
        assert!(!settings.sync.auto);
    }

    #[test]
    fn ui_settings_are_written_into_config() {
        let mut config = Config::default();
        let settings = Settings {
            theme: ThemeChoice::Light,
            reduce_motion: Some(false),
            math_syntax: MathSyntax::Typst,
            amoled: true,
            ..Settings::default()
        };

        assert!(apply_ui_settings(&mut config, &settings));
        assert_eq!(config.ui.theme, ThemeChoice::Light);
        assert_eq!(config.ui.reduce_motion, Some(false));
        assert_eq!(config.ui.math_syntax, MathSyntax::Typst);
        assert!(config.ui.amoled);
        assert!(!apply_ui_settings(&mut config, &settings));
    }

    #[test]
    fn a_new_collection_takes_the_configured_defaults() {
        use ranki_model::Store;

        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("collection.anki2");
        let mut collection = ranki_storage::Collection::create(&path)
            .expect("create collection");
        let mut config = Config::default();
        config.defaults.rollover = 9;
        config.defaults.new_per_day = 5;
        config.defaults.reviews_per_day = 50;

        super::apply_defaults(&mut collection, &config.defaults)
            .expect("apply defaults");

        assert_eq!(collection.anki_config().expect("config").rollover, 9);
        let settings = collection
            .deck_settings(1)
            .expect("deck settings")
            .expect("default deck");
        assert_eq!(settings.new_per_day, 5);
        assert_eq!(settings.reviews_per_day, 50);

        drop(collection);
        let reopened =
            ranki_storage::Collection::open(&path).expect("reopen collection");
        assert_eq!(reopened.anki_config().expect("config").rollover, 9);
        assert_eq!(
            reopened
                .deck_settings(1)
                .expect("deck settings")
                .expect("default deck")
                .new_per_day,
            5
        );
    }

    #[test]
    fn stock_defaults_leave_a_new_collection_untouched() {
        use ranki_model::Store;

        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("collection.anki2");
        let mut collection = ranki_storage::Collection::create(&path)
            .expect("create collection");
        super::apply_defaults(&mut collection, &Config::default().defaults)
            .expect("apply defaults");
        assert_eq!(collection.anki_config().expect("config").rollover, 4);
        assert_eq!(
            collection
                .deck_settings(1)
                .expect("deck settings")
                .expect("default deck"),
            ranki_model::DeckSettings::default()
        );
    }

    #[test]
    fn saved_config_keeps_the_math_syntax_after_a_reload() {
        let mut config = Config::default();
        let settings = Settings {
            math_syntax: MathSyntax::Typst,
            ..Settings::default()
        };
        assert!(apply_ui_settings(&mut config, &settings));
        let text = toml::to_string(&config).expect("serialize config");
        assert_eq!(parse_config(&text).ui.math_syntax, MathSyntax::Typst);
    }
}
