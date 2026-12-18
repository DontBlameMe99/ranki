#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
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
use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;

pub fn start() {
    rune::embed::prewarm();
    let Some(data_dir) = data_dir() else {
        eprintln!("ranki: cannot resolve the data directory on Android");
        return;
    };
    let Some(config_dir) = config_dir() else {
        eprintln!("ranki: cannot resolve the config directory on Android");
        return;
    };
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
    let startup =
        ranki_ui::Startup::new(Box::new(store), settings, save_settings)
            .with_startup_sync(Arc::new(Mutex::new(None::<SyncOutcome>)), true)
            .with_shared_update(shared_update);
    ranki_ui::run(startup);
}

pub use ranki_android_jni::{
    Java_dev_ranki_android_RankiLifecycle_nativeForeground,
    Java_dev_ranki_android_RankiLifecycle_nativeKeepsScreenAwake,
};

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

// Rune's Kotlin host does not pass Context files to Rust, so resolve its private folder from the process name.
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
