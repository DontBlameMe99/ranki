use ranki_model::DataPaths;
use ranki_storage::Collection;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Once;
use std::thread;

use crate::CliError;
use crate::CliResult;
use crate::backup;
use crate::cli::Cli;
use crate::cli::Command;
use crate::commands::limits::DeckLimitsArgs;
use crate::commands::limits::RolloverArgs;
use crate::commands::package::ImportPlan;
use crate::commands::shared::update_once;
use crate::config;
use crate::dispatch::CommandSession;
use crate::dispatch::dispatch_command;
use crate::optimize;
use crate::output::OutputFormat;
use crate::store::now_secs;
use crate::sync;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShutdownSync {
    Allowed,
    Blocked,
}

#[cfg(feature = "desktop")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupSyncDelivery {
    RunNow,
    DeferredToWindow,
}

#[cfg(feature = "desktop")]
impl StartupSyncDelivery {
    const fn defers_to_window(self) -> bool {
        matches!(self, Self::DeferredToWindow)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuitSync {
    Inline,
    AfterQuit,
}

pub struct SyncRun {
    pub settings: config::Settings,
    pub final_settings: config::Settings,
    pub auth: Option<sync::SyncAuth>,
    startup_sync: Option<SyncOutcome>,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    shutdown_allowed: ShutdownSync,
    #[cfg(feature = "desktop")]
    pub startup_delivery: StartupSyncDelivery,
    pub import_plan: Option<ImportPlan>,
    #[cfg(feature = "desktop")]
    pub shared_update: Option<String>,
    pub output: OutputFormat,
    after_quit: QuitSync,
    restore_endpoint: Option<String>,
}

impl SyncRun {
    pub const fn is_restore(&self) -> bool {
        match &self.import_plan {
            Some(plan) => plan.is_restore(),
            None => false,
        }
    }

    #[cfg(feature = "desktop")]
    pub const fn startup_sync_in_window(&self) -> bool {
        self.startup_delivery.defers_to_window()
    }
}

pub struct CliRunner<'a> {
    pub config: &'a mut config::Config,
    pub transport: &'a mut dyn SyncTransport,
    pub paths: DataPaths,
    restore_endpoint: Option<String>,
}

impl CliRunner<'_> {
    #[cfg(test)]
    pub fn run(self, cli: Cli) -> CliResult<()> {
        validate_sync_flags(&cli)?;
        let settings =
            resolve_sync_settings(&cli, self.config, self.paths.clone())?;
        self.run_with_settings(cli, settings)
    }

    fn run_with_settings(
        mut self,
        cli: Cli,
        settings: config::Settings,
    ) -> CliResult<()> {
        #[cfg(feature = "desktop")]
        let window =
            matches!(cli.command.as_ref(), None | Some(Command::Gui { .. }));
        #[cfg(not(feature = "desktop"))]
        let window = false;
        let server = matches!(
            cli.command.as_ref(),
            Some(Command::Connect { .. } | Command::Mcp)
        );
        if !window && server {
            spawn_launch_backup(self.config.clone(), self.paths.clone());
        } else if !window
            && backup_needed(cli.command.as_ref())
            && let Err(error) = backup::at_launch(self.config, &self.paths)
        {
            eprintln!("ranki: backup: {error}");
        }
        let (command, mut run) = match self.setup(cli, settings) {
            Ok(setup) => setup,
            Err(error) => {
                restore_sync_endpoint(
                    &self.paths.sync_state,
                    self.restore_endpoint.take(),
                );
                return Err(error);
            }
        };
        let result = {
            let mut session = CommandSession {
                run: &mut run,
                config: self.config,
                transport: self.transport,
            };
            dispatch_command(command, &mut session)
        };
        finish_sync_run(run, self.transport, result)
    }

    fn setup(
        &mut self,
        mut cli: Cli,
        mut settings: config::Settings,
    ) -> CliResult<(Command, SyncRun)> {
        let output = cli.output();
        #[cfg(feature = "desktop")]
        let command = cli.command.take().unwrap_or(Command::Gui {
            rune_args: Vec::new(),
        });
        #[cfg(not(feature = "desktop"))]
        let command = cli.command.take().unwrap_or(Command::Decks);
        let collection_path = settings.paths.collection.clone();
        let import_plan = stage_import(&command, &collection_path)?;
        #[cfg(feature = "desktop")]
        let shared_update = linked_update(&command, &settings);
        #[cfg(not(feature = "desktop"))]
        let _ = linked_update(&command, &settings);
        let manual_sync = matches!(&command, Command::Sync { .. });
        let needs_auth = manual_sync
            || matches!(command, Command::SyncAfterQuit)
            || automatic_sync_allowed(&command);
        let (auth, auto_sync_enabled) = if needs_auth {
            sync::startup_credentials(&settings, manual_sync)
        } else {
            (None, false)
        };
        let auto_sync = auto_sync_enabled && automatic_sync_allowed(&command);
        #[cfg(feature = "desktop")]
        let startup_delivery = if matches!(&command, Command::Gui { .. })
            && sync::hand_key_to_window(&settings, auth.as_ref())
        {
            StartupSyncDelivery::DeferredToWindow
        } else {
            StartupSyncDelivery::RunNow
        };
        let startup_sync_result = Arc::new(Mutex::new(None::<SyncOutcome>));
        let (startup_sync, shutdown_allowed) = StartupSyncRun {
            settings: &settings,
            auth: auth.as_ref(),
            auto_sync,
            #[cfg(feature = "desktop")]
            delivery: startup_delivery,
            result: &startup_sync_result,
        }
        .run(self.transport);
        if startup_sync.is_some() {
            maybe_optimize(self.config, &settings);
            config::apply_scheduler_settings(&mut settings, self.config);
        }
        let final_settings = settings.clone();
        #[cfg(feature = "desktop")]
        let after_quit = if matches!(&command, Command::Gui { .. }) {
            QuitSync::AfterQuit
        } else {
            QuitSync::Inline
        };
        #[cfg(not(feature = "desktop"))]
        let after_quit = QuitSync::Inline;
        Ok((
            command,
            SyncRun {
                settings,
                final_settings,
                auth,
                startup_sync,
                startup_sync_result,
                shutdown_allowed,
                #[cfg(feature = "desktop")]
                startup_delivery,
                import_plan,
                #[cfg(feature = "desktop")]
                shared_update,
                output,
                after_quit,
                restore_endpoint: self.restore_endpoint.take(),
            },
        ))
    }
}

fn validate_sync_flags(cli: &Cli) -> CliResult<()> {
    if matches!(cli.sync_enabled(), Some(false))
        && matches!(&cli.command, Some(Command::Sync { .. }))
    {
        return Err(CliError::Message(String::from(
            "sync: --no-sync cannot be combined with the sync command",
        )));
    }
    if matches!(
        &cli.command,
        Some(
            Command::Sync {
                full_upload: true,
                ..
            } | Command::Sync {
                full_download: true,
                ..
            },
        )
    ) && !matches!(&cli.command, Some(Command::Sync { yes: true, .. }))
    {
        return Err(CliError::Message(String::from(
            "sync: --full-upload and --full-download require --yes",
        )));
    }
    Ok(())
}

#[cfg(test)]
fn resolve_sync_settings(
    cli: &Cli,
    config: &config::Config,
    paths: DataPaths,
) -> CliResult<config::Settings> {
    let settings = config::resolve_settings(cli, config, paths);
    let _ = apply_sync_endpoint(cli, &settings)?;
    Ok(settings)
}

fn apply_sync_endpoint(
    cli: &Cli,
    settings: &config::Settings,
) -> CliResult<Option<String>> {
    let Some(endpoint) = settings.sync.endpoint.as_deref() else {
        return Ok(None);
    };
    let restore = cli.sync_endpoint.is_some().then(|| {
        ranki_sync::SyncState::load(&settings.paths.sync_state)
            .ok()
            .map_or_else(
                || ranki_sync::DEFAULT_ENDPOINT.to_owned(),
                |state| state.endpoint,
            )
    });
    if let Err(error) =
        ranki_sync::set_endpoint(&settings.paths.sync_state, endpoint)
    {
        if cli.sync_endpoint.is_some() {
            return Err(CliError::Message(format!("sync endpoint: {error}")));
        }
        eprintln!("ranki: sync endpoint: {error}; using the default endpoint");
        let _ = ranki_sync::set_endpoint(
            &settings.paths.sync_state,
            ranki_sync::DEFAULT_ENDPOINT,
        );
    }
    Ok(restore)
}

fn restore_sync_endpoint(path: &Path, endpoint: Option<String>) {
    let Some(previous) = endpoint else {
        return;
    };
    if let Err(error) = ranki_sync::set_endpoint(path, &previous) {
        let active = ranki_sync::SyncState::load(path)
            .map(|state| state.endpoint)
            .ok();
        if let Some(active_endpoint) = active {
            eprintln!(
                "ranki: sync endpoint: cannot restore {previous}: {error}; {active_endpoint} remains active"
            );
        } else {
            eprintln!(
                "ranki: sync endpoint: cannot restore {previous}: {error}"
            );
        }
    }
}

fn stage_import(
    command: &Command,
    collection_path: &Path,
) -> CliResult<Option<ImportPlan>> {
    let Command::Import(args) = command else {
        return Ok(None);
    };
    let plan = ImportPlan::stage(
        &args.package,
        collection_path,
        args.allows_restore(),
    )?;
    Ok(Some(plan))
}

struct StartupSyncRun<'a> {
    settings: &'a config::Settings,
    auth: Option<&'a sync::SyncAuth>,
    auto_sync: bool,
    #[cfg(feature = "desktop")]
    delivery: StartupSyncDelivery,
    result: &'a Arc<Mutex<Option<SyncOutcome>>>,
}

const fn shutdown_sync(auto_sync: bool) -> ShutdownSync {
    if auto_sync {
        ShutdownSync::Allowed
    } else {
        ShutdownSync::Blocked
    }
}

impl StartupSyncRun<'_> {
    fn run(
        self,
        transport: &mut dyn SyncTransport,
    ) -> (Option<SyncOutcome>, ShutdownSync) {
        if !self.auto_sync {
            return (None, shutdown_sync(self.auto_sync));
        }
        #[cfg(feature = "desktop")]
        if self.delivery.defers_to_window() {
            return (None, shutdown_sync(self.auto_sync));
        }
        let (startup_sync, startup_auth_failed) = sync::SyncAttempt {
            settings: self.settings,
            auth: self.auth,
        }
        .run(sync::TransportRef(transport));
        if startup_auth_failed && let Ok(mut guard) = self.result.lock() {
            *guard = Some(SyncOutcome::RetryLater {
                reason: SyncError::Auth.to_string(),
            });
        }
        let shutdown = if startup_auth_failed {
            ShutdownSync::Blocked
        } else {
            ShutdownSync::Allowed
        };
        (startup_sync, shutdown)
    }
}

pub fn run(cli: Cli) -> CliResult<()> {
    validate_sync_flags(&cli)?;
    let mut config = config::load();
    let data_dir =
        cli.data_dir
            .clone()
            .or_else(config::data_dir)
            .ok_or_else(|| {
                CliError::Message(
                    "cannot resolve Ranki's data directory; set RANKI_DATA_DIR"
                        .into(),
                )
            })?;
    let paths = DataPaths::new(data_dir);
    if let Some(requested) = cli.bench_collection.as_deref()
        && requested != paths.collection
    {
        return Err(CliError::Message(format!(
            "--collection is reserved for the benchmark harness and must be {}",
            paths.collection.display()
        )));
    }
    let settings = config::resolve_settings(&cli, &config, paths.clone());
    let restore_endpoint = apply_sync_endpoint(&cli, &settings)?;
    let mut transport = sync::lazy_http_transport(&settings);
    CliRunner {
        config: &mut config,
        transport: &mut transport,
        paths,
        restore_endpoint,
    }
    .run_with_settings(cli, settings)
}

fn spawn_launch_backup(config: config::Config, paths: DataPaths) {
    thread::spawn(move || {
        if let Err(error) = backup::at_launch(&config, &paths) {
            eprintln!("ranki: backup: {error}");
        }
    });
}

fn linked_update(
    command: &Command,
    settings: &config::Settings,
) -> Option<String> {
    if (automatic_sync_allowed(command)
        || matches!(command, Command::Connect { .. }))
        && !matches!(command, Command::Import { .. })
    {
        update_once(settings)
    } else {
        None
    }
}

fn finish_sync_run(
    mut run: SyncRun,
    transport: &mut dyn SyncTransport,
    result: CliResult<()>,
) -> CliResult<()> {
    if let Ok(guard) = run.startup_sync_result.lock()
        && guard.is_some()
    {
        run.startup_sync.clone_from(&guard);
    }
    let (shutdown_auth, shutdown_sync) = if run.shutdown_allowed
        == ShutdownSync::Allowed
        && !run.is_restore()
        && run.final_settings.sync.enabled
        && run.final_settings.sync.auto
    {
        sync::startup_credentials(&run.final_settings, false)
    } else {
        (None, false)
    };
    let startup_settled = run.startup_sync.as_ref().is_some_and(|outcome| {
        !matches!(outcome, SyncOutcome::RetryLater { .. })
    });
    let restore_endpoint = run.restore_endpoint.take();
    if shutdown_sync && startup_settled {
        if run.after_quit == QuitSync::AfterQuit {
            restore_sync_endpoint(
                &run.final_settings.paths.sync_state,
                restore_endpoint,
            );
            sync::after_quit(&run.final_settings);
        } else {
            let _ = sync::SyncAttempt {
                settings: &run.final_settings,
                auth: shutdown_auth.as_ref(),
            }
            .run(sync::TransportRef(transport));
            restore_sync_endpoint(
                &run.final_settings.paths.sync_state,
                restore_endpoint,
            );
        }
    } else {
        restore_sync_endpoint(
            &run.final_settings.paths.sync_state,
            restore_endpoint,
        );
    }
    result
}
pub const fn automatic_sync_allowed(command: &Command) -> bool {
    !matches!(
        command,
        Command::SyncAfterQuit
            | Command::Mcp
            | Command::Connect { .. }
            | Command::Check { .. }
            | Command::MediaPurge { .. }
            | Command::Shared { .. }
            | Command::Sync { status: true, .. }
    ) && !is_read_only(command)
}

pub const fn is_read_only(command: &Command) -> bool {
    matches!(
        command,
        Command::Decks
            | Command::Due(_)
            | Command::Search(_)
            | Command::Show { .. }
            | Command::Models
            | Command::Stats { .. }
            | Command::DeckLimits(DeckLimitsArgs {
                new: None,
                reviews: None,
                ..
            })
            | Command::Rollover(RolloverArgs { set: None })
    )
}

pub const fn backup_needed(command: Option<&Command>) -> bool {
    #[cfg(feature = "desktop")]
    if matches!(command, Some(Command::Gui { .. })) {
        return false;
    }
    match command {
        Some(actual) => {
            !is_read_only(actual)
                && !matches!(actual, Command::Sync { status: true, .. })
        }
        None => false,
    }
}

pub fn maybe_optimize(
    config: &mut config::Config,
    settings: &config::Settings,
) {
    if optimize_pass(config, settings)
        && let Err(error) = config::save(config)
    {
        eprintln!("ranki: config: cannot save: {error}");
    }
}

fn warn_collection_once(collection: &Collection) {
    static WARNED: Once = Once::new();
    WARNED.call_once(|| {
        let Ok(warnings) = collection.collection_warnings() else {
            return;
        };
        for warning in warnings {
            eprintln!("ranki: collection: {warning}");
        }
    });
}

pub fn optimize_pass(
    config: &mut config::Config,
    settings: &config::Settings,
) -> bool {
    let Ok(now) = now_secs() else {
        return false;
    };
    if !settings.paths.collection.exists() {
        return false;
    }
    let Ok(mut collection) = Collection::open(&settings.paths.collection)
    else {
        eprintln!("ranki: auto-optimize: cannot open the collection");
        return false;
    };
    warn_collection_once(&collection);
    if !config.scheduler.auto_optimize {
        return false;
    }
    let before = config.scheduler.clone();
    let Ok(timing) = collection.timing(now) else {
        eprintln!("ranki: auto-optimize: cannot read collection timing");
        return false;
    };
    optimize::maybe_auto_optimize(&mut collection, config, &timing);
    config.scheduler != before
}

#[cfg(test)]
mod tests {
    use ranki_format::export_colpkg;
    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;
    use ranki_sync::SyncPaths;
    use std::fs;

    use super::CliRunner;
    use super::apply_sync_endpoint;
    use super::restore_sync_endpoint;
    use crate::config;
    use crate::store::now_secs;
    use crate::store::open_or_create;
    use crate::test_cli::parse;
    use crate::test_cli::seeded_package_source;

    fn uploaded() -> MockResponse {
        MockResponse::ok_bytes(b"OK".to_vec()).unwrap()
    }

    fn remote_meta() -> MockResponse {
        remote_meta_with_usn(1)
    }

    fn remote_meta_after_upload() -> MockResponse {
        remote_meta_with_usn(2)
    }

    fn remote_meta_with_usn(usn: i32) -> MockResponse {
        MockResponse::ok_json(&serde_json::json!({
            "mod": 1_700_000_000_000_i64,
            "scm": 1_700_000_000_000_i64,
            "usn": usn,
            "ts": now_secs().unwrap(),
            "empty": false,
            "cont": true,
        }))
        .unwrap()
    }

    #[test]
    fn colpkg_restore_does_not_upload_at_shutdown() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(open_or_create(&paths.collection).is_ok());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({
                "version": 1,
                "endpoint": ranki_sync::DEFAULT_ENDPOINT,
                "host_key": "stored-hkey",
                "last_mod": null,
                "last_usn": 0,
                "last_media_usn": 0,
                "last_success": null,
                "failures": 0,
            })
            .to_string(),
        )
        .unwrap();
        let sync_paths = SyncPaths::new(
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
        );
        let mut seed = ranki_sync::SyncClient::new(
            MockTransport::new()
                .with_response(SyncMethod::Meta, remote_meta())
                .with_response(SyncMethod::Upload, uploaded())
                .with_response(SyncMethod::Meta, remote_meta_after_upload()),
            sync_paths,
        )
        .unwrap();
        seed.full_upload().unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, remote_meta())
            .with_response(SyncMethod::Meta, remote_meta())
            .with_response(SyncMethod::Meta, remote_meta());
        let sync_state = paths.sync_state.clone();
        let mut config = ranki_model::Config::default();
        config.sync.enabled = true;
        config.scheduler.auto_optimize = false;
        let cli =
            parse(&["ranki", "import", package.to_str().unwrap(), "--yes"]);
        CliRunner {
            config: &mut config,
            transport: &mut transport,
            paths: paths.clone(),
            restore_endpoint: None,
        }
        .run(cli)
        .unwrap();
        assert!(
            !transport
                .requests()
                .iter()
                .any(|request| request.method == SyncMethod::Upload)
        );
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&sync_state).unwrap()).unwrap();
        assert_eq!(state["last_local_mod"], 0);

        let mut next_transport =
            MockTransport::new().with_response(SyncMethod::Meta, remote_meta());
        let mut next_config = config;
        CliRunner {
            config: &mut next_config,
            transport: &mut next_transport,
            paths,
            restore_endpoint: None,
        }
        .run(parse(&["ranki", "deck-create", "After Restore"]))
        .unwrap();
        assert!(
            !next_transport
                .requests()
                .iter()
                .any(|request| request.method == SyncMethod::Upload)
        );
    }

    #[test]
    fn startup_keeps_a_redirected_endpoint_and_restores_a_cli_override() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        ranki_sync::set_endpoint(
            &paths.sync_state,
            "https://sync7.ankiweb.net/",
        )
        .unwrap();
        let config = ranki_model::Config::default();
        let cli = parse(&["ranki", "decks"]);
        let settings = config::resolve_settings(&cli, &config, paths.clone());
        let restore = apply_sync_endpoint(&cli, &settings).unwrap();
        assert!(restore.is_none());
        assert_eq!(
            ranki_sync::SyncState::load(&paths.sync_state)
                .unwrap()
                .endpoint,
            "https://sync7.ankiweb.net/"
        );

        let cli = parse(&[
            "ranki",
            "--sync-endpoint",
            "http://127.0.0.1:8765",
            "decks",
        ]);
        let settings = config::resolve_settings(&cli, &config, paths.clone());
        let restore = apply_sync_endpoint(&cli, &settings).unwrap();
        assert_eq!(
            ranki_sync::SyncState::load(&paths.sync_state)
                .unwrap()
                .endpoint,
            "http://127.0.0.1:8765/"
        );
        assert_eq!(restore.as_deref(), Some("https://sync7.ankiweb.net/"));
        restore_sync_endpoint(&paths.sync_state, restore);
        assert_eq!(
            ranki_sync::SyncState::load(&paths.sync_state)
                .unwrap()
                .endpoint,
            "https://sync7.ankiweb.net/"
        );
    }
}
