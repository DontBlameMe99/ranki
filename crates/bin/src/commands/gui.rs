//! The review window subcommand.

use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;
use std::sync::Arc;
use std::sync::Mutex;
use std::thread;

use crate::CliError;
use crate::CliResult;
use crate::config;
use crate::run::maybe_optimize;
use crate::store::open_or_create;

#[cfg(feature = "desktop")]
#[expect(
    clippy::too_many_arguments,
    reason = "GUI startup owns settings, config, layout, and sync scheduling inputs"
)]
pub fn open_gui(
    settings: &config::Settings,
    config: &config::Config,
    sync_at_startup: bool,
    startup_sync_result: &Arc<Mutex<Option<SyncOutcome>>>,
) -> CliResult<Option<config::Settings>> {
    let collection = open_or_create(&settings.paths.collection)?;
    drop(collection);
    let store = ReopeningCollection::new(&settings.paths.collection);
    let mut options = settings.clone();
    options.ui_state = config::load_ui_state();
    let saved = Arc::new(Mutex::new(config.clone()));
    let optimize_config = Arc::clone(&saved);
    let optimize_settings = settings.clone();
    thread::spawn(move || {
        let Ok(mut guard) = optimize_config.lock() else {
            return;
        };
        maybe_optimize(&mut guard, &optimize_settings);
    });
    let latest = Arc::new(Mutex::new(None::<config::Settings>));
    let latest_for_saver = Arc::clone(&latest);
    let save_settings: ranki_ui::SettingsSaver = Arc::new(move |current| {
        {
            let mut latest_guard = latest_for_saver
                .lock()
                .map_err(|_| String::from("settings lock poisoned"))?;
            *latest_guard = Some(current.clone());
        }
        let state_result = config::save_ui_state(&current.ui_state);
        let mut config_guard = saved
            .lock()
            .map_err(|_| String::from("config lock poisoned"))?;
        let mut updated = config_guard.clone();
        let sync_changed = updated.sync.enabled != current.sync.enabled
            || updated.sync.auto_sync != current.sync.auto
            || updated.sync.username != current.sync.username;
        let study_changed = config::apply_study_settings(&mut updated, current);
        let ui_changed = config::apply_ui_settings(&mut updated, current);
        let config_result = if sync_changed || study_changed || ui_changed {
            updated.sync.enabled = current.sync.enabled;
            updated.sync.auto_sync = current.sync.auto;
            updated.sync.username.clone_from(&current.sync.username);
            config::save(&updated).map(|()| *config_guard = updated)
        } else {
            Ok(())
        };
        state_result
            .and(config_result)
            .map_err(|error| error.to_string())
    });
    ranki_ui::run(
        Box::new(store),
        options,
        save_settings,
        sync_at_startup,
        Arc::clone(startup_sync_result),
    );
    let latest_guard = latest.lock().map_err(|_| {
        CliError::Message(String::from("settings lock poisoned"))
    })?;
    Ok(latest_guard.clone())
}
