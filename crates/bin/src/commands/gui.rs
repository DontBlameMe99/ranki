//! The review window subcommand.

use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::CliError;
use crate::CliResult;
use crate::backup;
use crate::config;
use crate::optimize as optimizer;
use crate::run::optimize_pass;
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
    shared_update: Option<&str>,
) -> CliResult<Option<config::Settings>> {
    let collection = open_or_create(&settings.paths.collection)?;
    drop(collection);
    let store = ReopeningCollection::new(&settings.paths.collection);
    let mut options = settings.clone();
    config::apply_scheduler_settings(&mut options, config);
    options.ui_state = config::load_ui_state();
    let saved = Arc::new(Mutex::new(config.clone()));
    let latest = Arc::new(Mutex::new(None::<config::Settings>));
    let scheduler_update = spawn_startup_work(&saved, config, settings);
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
        let shortcuts_changed =
            config::apply_shortcuts_settings(&mut updated, current);
        let config_result = if sync_changed
            || study_changed
            || backup_changed
            || ui_changed
            || shortcuts_changed
        {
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
        shared_update.map(str::to_owned),
        scheduler_update,
    );
    let latest_guard = latest.lock().map_err(|_| {
        CliError::Message(String::from("settings lock poisoned"))
    })?;
    Ok(latest_guard.clone())
}

/// Runs the launch backup and any due optimizer pass beside the window.
///
/// Both work on the whole collection and can take seconds on a large one, so
/// they start after the window is up instead of holding it shut. The pass
/// publishes the weights it fitted, and the window adopts them for the rest of
/// this session, which is what the pass is for.
fn spawn_startup_work(
    config_state: &Arc<Mutex<config::Config>>,
    config: &config::Config,
    settings: &config::Settings,
) -> ranki_ui::SchedulerUpdate {
    let update: ranki_ui::SchedulerUpdate = Arc::new(Mutex::new(None));
    let published = Arc::clone(&update);
    let shared = Arc::clone(config_state);
    let backup_config = config.clone();
    let launch_settings = settings.clone();
    let spawned = thread::Builder::new()
        .name(String::from("ranki-startup"))
        .spawn(move || {
            if let Err(error) =
                backup::at_launch(&backup_config, &launch_settings.paths)
            {
                eprintln!("ranki: backup: {error}");
            }
            let Some(params) = fit_scheduler(&shared, &launch_settings) else {
                return;
            };
            if let Ok(mut slot) = published.lock() {
                *slot = Some(params);
            }
        });
    if spawned.is_err() {
        eprintln!("ranki: startup: cannot start the background work");
    }
    update
}

/// Fits new scheduler weights from the review log and stores them.
///
/// The fit runs on a copy of the config, so a settings write from the window
/// never waits for it. Only the fitted section is written back.
fn fit_scheduler(
    shared: &Arc<Mutex<config::Config>>,
    settings: &config::Settings,
) -> Option<ranki_core::FsrsParams> {
    let mut working = shared.lock().ok()?.clone();
    if !optimize_pass(&mut working, settings) {
        return None;
    }
    let params = optimizer::configured_params(&working);
    let mut guard = shared.lock().ok()?;
    guard.scheduler.clone_from(&working.scheduler);
    if let Err(error) = config::save(&guard) {
        eprintln!("ranki: config: cannot save: {error}");
    }
    Some(params)
}
