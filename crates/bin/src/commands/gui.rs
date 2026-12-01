//! The review window subcommand.

use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;
use std::sync::Arc;
use std::sync::Mutex;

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
    config: &mut config::Config,
    sync_at_startup: bool,
    startup_sync_result: &Arc<Mutex<Option<SyncOutcome>>>,
) -> CliResult<Option<config::Settings>> {
    let collection = open_or_create(&settings.paths.collection)?;
    drop(collection);
    // Runs before the window opens, so this session schedules with the weights
    // the pass just fitted instead of waiting for the next launch.
    maybe_optimize(config, settings);
    let store = ReopeningCollection::new(&settings.paths.collection);
    let mut options = settings.clone();
    config::apply_scheduler_settings(&mut options, config);
    options.ui_state = config::load_ui_state();
    let saved = Arc::new(Mutex::new(config.clone()));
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
        let backup_changed =
            config::apply_backup_settings(&mut updated, current);
        let ui_changed = config::apply_ui_settings(&mut updated, current);
        let config_result =
            if sync_changed || study_changed || backup_changed || ui_changed {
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
