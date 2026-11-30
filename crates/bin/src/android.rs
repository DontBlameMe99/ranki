//! Android entry point. Rune's Kotlin host loads this crate and calls `start`.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use ranki_model::Config;
use ranki_model::DataPaths;
use ranki_model::Settings;
use ranki_model::UiState;
use ranki_model::config::parse;
use ranki_storage::Collection;
use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;

/// Starts Ranki from `rune::android_main!`.
pub fn start() {
    let Some(data_dir) = data_dir() else {
        eprintln!("ranki: cannot resolve the data directory on Android");
        return;
    };
    let Some(config_dir) = config_dir() else {
        eprintln!("ranki: cannot resolve the config directory on Android");
        return;
    };
    if let Err(error) = prepare(&data_dir, &config_dir) {
        eprintln!("ranki: cannot prepare storage: {error}");
        return;
    }

    let paths = DataPaths::new(&data_dir);
    let saved_ui = load_ui_state(&config_dir);
    let mut config = load_config(&config_dir);
    saved_ui.apply_to_config(&mut config);
    let mut settings = Settings::resolve(&config, paths);
    settings.ui_state = saved_ui;

    let save_settings: ranki_ui::SettingsSaver =
        Arc::new(move |current| save_settings(&config_dir, current));
    let store = ReopeningCollection::new(&settings.paths.collection);
    ranki_ui::run(
        Box::new(store),
        settings,
        save_settings,
        false,
        Arc::new(Mutex::new(None::<SyncOutcome>)),
    );
}

// Rune's Kotlin host does not pass Context files to Rust, so Android resolves
// the app's private folder from the process name, as the platform names it.

fn data_dir() -> Option<PathBuf> {
    explicit_dir("RANKI_DATA_DIR")
        .or_else(|| package_files_dir().map(|files| files.join("ranki")))
        .or_else(|| xdg_dir("XDG_DATA_HOME", "ranki"))
        .or_else(|| home_dir(Path::new(".local/share/ranki")))
}

fn config_dir() -> Option<PathBuf> {
    explicit_dir("RANKI_CONFIG_DIR")
        .or_else(|| {
            package_files_dir().map(|files| files.join("config").join("ranki"))
        })
        .or_else(|| xdg_dir("XDG_CONFIG_HOME", "ranki"))
        .or_else(|| home_dir(Path::new(".config/ranki")))
}

/// The app's private files folder. Android names the process after the
/// package, and the same folder lives under `/data/user/0` and `/data/data`.
/// The package folder exists once the app is installed. `files` appears only
/// after the framework creates it, so a first launch resolves it from here.
fn package_files_dir() -> Option<PathBuf> {
    let cmdline = fs::read_to_string("/proc/self/cmdline").ok()?;
    let package = cmdline.split('\0').next()?.trim();
    if package.is_empty() || package.contains('/') {
        return None;
    }
    ["/data/user/0", "/data/data"]
        .iter()
        .map(|base| Path::new(base).join(package))
        .find(|app| app.is_dir())
        .map(|app| app.join("files"))
}

fn explicit_dir(name: &str) -> Option<PathBuf> {
    env::var_os(name).filter(non_empty).map(PathBuf::from)
}

fn xdg_dir(name: &str, suffix: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(non_empty)
        .map(|base| PathBuf::from(base).join(suffix))
}

fn home_dir(suffix: &Path) -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(non_empty)
        .map(|home| PathBuf::from(home).join(suffix))
}

fn non_empty(value: &OsString) -> bool {
    !value.is_empty()
}

fn prepare(data_dir: &Path, config_dir: &Path) -> Result<(), String> {
    let paths = DataPaths::new(data_dir);
    fs::create_dir_all(data_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&paths.media_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(config_dir).map_err(|error| error.to_string())?;
    let opened = if paths.collection.exists() {
        Collection::open(&paths.collection)
    } else {
        Collection::create(&paths.collection)
    };
    opened.map(drop).map_err(|error| error.to_string())
}

fn load_config(config_dir: &Path) -> Config {
    let path = config_dir.join("config.toml");
    match fs::read_to_string(&path) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Config::default()
        }
        Err(error) => {
            eprintln!("ranki: config: cannot read {}: {error}", path.display());
            Config::default()
        }
    }
}

fn load_ui_state(config_dir: &Path) -> UiState {
    let path = config_dir.join("ui-state.toml");
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_else(|error| {
            eprintln!(
                "ranki: ui state: cannot read {}: {error}",
                path.display()
            );
            UiState::default()
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            UiState::default()
        }
        Err(error) => {
            eprintln!(
                "ranki: ui state: cannot read {}: {error}",
                path.display()
            );
            UiState::default()
        }
    }
}

fn save_settings(config_dir: &Path, current: &Settings) -> Result<(), String> {
    let config_path = config_dir.join("config.toml");
    let mut config = load_config(config_dir);
    config.sync.enabled = current.sync.enabled;
    config.sync.username.clone_from(&current.sync.username);
    // Android writes the whole file on every save, so the change flag is moot.
    let _ = ranki_model::config::apply_ui_settings(&mut config, current);
    write_toml(&config_path, &config)?;
    write_toml(&config_dir.join("ui-state.toml"), &current.ui_state)
}

fn write_toml<T: serde::Serialize>(
    path: &Path,
    value: &T,
) -> Result<(), String> {
    let text = toml::to_string(value).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, text).map_err(|error| error.to_string())
}

rune::android_main!(start);
