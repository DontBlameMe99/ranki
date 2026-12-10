//! Android entry point. Rune's Kotlin host loads this crate and calls `start`.

use std::env;
use std::ffi::OsString;
use std::ffi::c_void;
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
use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;

/// Starts Ranki from `rune::android_main!`.
pub fn start() {
    // The first frame waits for Rune's renderer and its shader compile, which
    // is most of a cold start. Start both on Rune's own thread while Android is
    // still making the window.
    rune::embed::prewarm();
    let Some(data_dir) = data_dir() else {
        eprintln!("ranki: cannot resolve the data directory on Android");
        return;
    };
    let Some(config_dir) = config_dir() else {
        eprintln!("ranki: cannot resolve the config directory on Android");
        return;
    };
    // Window state is not worth refusing to start over, which is also how the
    // desktop build treats a missing cache directory.
    let cache_dir = cache_dir();
    if cache_dir.is_none() {
        eprintln!(
            "ranki: cannot resolve the cache directory on Android; window state will not persist"
        );
    }
    if let Err(error) = prepare(&data_dir, &config_dir) {
        eprintln!("ranki: cannot prepare storage: {error}");
        return;
    }

    let paths = DataPaths::new(&data_dir);
    let saved_ui = cache_dir
        .as_deref()
        .map_or_else(UiState::default, load_ui_state);
    let config = load_config(&config_dir);
    let mut settings = Settings::resolve(&config, paths);
    settings.ui_state = saved_ui;
    let endpoint = settings
        .sync
        .endpoint
        .clone()
        .unwrap_or_else(|| ranki_sync::DEFAULT_ENDPOINT.to_owned());
    if let Err(error) =
        ranki_sync::set_endpoint(&settings.paths.sync_state, &endpoint)
    {
        eprintln!("ranki: sync endpoint: {error}; using the default endpoint");
        let _ = ranki_sync::set_endpoint(
            &settings.paths.sync_state,
            ranki_sync::DEFAULT_ENDPOINT,
        );
    }

    let save_settings: ranki_ui::SettingsSaver = Arc::new(move |current| {
        save_settings(&config_dir, cache_dir.as_deref(), current)
    });
    let store = ReopeningCollection::new(&settings.paths.collection);
    let shared_update = linked_update(&settings.paths);
    ranki_ui::run(
        Box::new(store),
        settings,
        save_settings,
        // Android has no command line to sync before the window, so the
        // window runs the sync itself.
        true,
        Arc::new(Mutex::new(None::<SyncOutcome>)),
        shared_update,
        // Android runs no optimizer pass, so the slot stays empty.
        ranki_ui::SchedulerUpdate::default(),
    );
}

/// Tells the window the activity came back to the foreground.
///
/// Rune's Android host reports no window focus, so `RuneActivity` says so
/// itself, before it hands the resume to Rune. The frame that follows syncs.
#[expect(unsafe_code, reason = "the JVM looks the function up by this name")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ranki_android_RankiLifecycle_nativeForeground(
    _env: *mut c_void,
    _lifecycle: *mut c_void,
) {
    ranki_ui::foreground();
}

/// Merges newer copies of the packages imports recorded, before the window
/// opens, and returns the line it shows when it does.
fn linked_update(paths: &DataPaths) -> Option<String> {
    match ranki_format::shared::update_linked(
        &paths.collection,
        &paths.media_dir,
    ) {
        Ok(summary) => summary.message(),
        Err(error) => {
            eprintln!("ranki: shared: {error}");
            None
        }
    }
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

fn cache_dir() -> Option<PathBuf> {
    explicit_dir("RANKI_CACHE_DIR")
        .or_else(|| {
            package_files_dir().map(|files| files.join("cache").join("ranki"))
        })
        .or_else(|| xdg_dir("XDG_CACHE_HOME", "ranki"))
        .or_else(|| home_dir(Path::new(".cache/ranki")))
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

/// Creates the folders the app writes to. The collection itself is opened by
/// the launch read, on its own thread, so the window never waits for SQLite.
fn prepare(data_dir: &Path, config_dir: &Path) -> Result<(), String> {
    let paths = DataPaths::new(data_dir);
    fs::create_dir_all(data_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&paths.media_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(config_dir).map_err(|error| error.to_string())
}

fn load_config(config_dir: &Path) -> Config {
    read_text(&config_dir.join("config.toml"), "config")
        .map_or_else(Config::default, |text| parse(&text))
}

fn load_ui_state(cache_dir: &Path) -> UiState {
    let path = cache_dir.join("ui-state.json");
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
            eprintln!(
                "ranki: ui state: cannot read {}: {error}",
                path.display()
            );
            UiState::default()
        }),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "ranki: ui state: cannot read {}: {error}",
                    path.display()
                );
            }
            UiState::default()
        }
    }
}

/// Reads a config file that may be absent, reporting only real I/O failures.
fn read_text(path: &Path, label: &str) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "ranki: {label}: cannot read {}: {error}",
                    path.display()
                );
            }
            None
        }
    }
}

fn save_settings(
    config_dir: &Path,
    cache_dir: Option<&Path>,
    current: &Settings,
) -> Result<(), String> {
    let config_path = config_dir.join("config.toml");
    let mut config = load_config(config_dir);
    config.sync.enabled = current.sync.enabled;
    config.sync.auto_sync = current.sync.auto;
    config.sync.username.clone_from(&current.sync.username);
    config.sync.endpoint.clone_from(&current.sync.endpoint);
    // Android writes the whole file on every save, so the change flag is moot.
    let _ = ranki_model::config::apply_ui_settings(&mut config, current);
    let _ = ranki_model::config::apply_shortcuts_settings(&mut config, current);
    write_toml(&config_path, &config)?;
    match cache_dir {
        Some(dir) => write_json(&dir.join("ui-state.json"), &current.ui_state),
        None => Ok(()),
    }
}

fn write_toml<T: serde::Serialize>(
    path: &Path,
    value: &T,
) -> Result<(), String> {
    let text = toml::to_string(value).map_err(|error| error.to_string())?;
    write_file(path, &text)
}

fn write_json<T: serde::Serialize>(
    path: &Path,
    value: &T,
) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| error.to_string())?;
    write_file(path, &format!("{text}\n"))
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, text).map_err(|error| error.to_string())
}

rune::android_main!(start);
