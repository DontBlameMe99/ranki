//! One command line session: local state, the sync that surrounds a command,
//! and the auto-optimize step after collection changes.

use ranki_format::PackageKind;
use ranki_format::detect_package_kind;
use ranki_format::shared::PackageState;
use ranki_format::shared::package_state;
use ranki_storage::Collection;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Once;
use std::thread;

use crate::CliError;
use crate::CliResult;
use crate::backup;
use crate::cli::Cli;
use crate::cli::Command;
use crate::commands::package::ImportSnapshot;
use crate::commands::package::has_colpkg_extension;
use crate::commands::shared::update_once;
use crate::config;
use crate::dispatch::dispatch_command;
use crate::optimize;
use crate::store::now_secs;
use crate::sync;

pub fn run(cli: Cli) -> CliResult<()> {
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
    let paths = ranki_model::DataPaths::new(data_dir);
    if let Some(requested) = cli.bench_collection.as_deref()
        && requested != paths.collection
    {
        return Err(CliError::Message(format!(
            "--collection is reserved for the benchmark harness and must be {}",
            paths.collection.display()
        )));
    }
    let settings = config::resolve_settings(&cli, &config, paths.clone());
    let mut transport = sync::lazy_http_transport(&settings);
    run_with_sync(cli, &mut config, &mut transport, paths)
}

/// CLI entry point with an injectable sync transport. Tests never reach HTTP.
#[expect(
    clippy::too_many_arguments,
    reason = "CLI entry point takes injected test seams"
)]
pub fn run_with_sync(
    cli: Cli,
    config: &mut config::Config,
    transport: &mut dyn SyncTransport,
    paths: ranki_model::DataPaths,
) -> CliResult<()> {
    // The window copies the collection on its own thread, so opening it never
    // waits for the copy. Every other command had its write after this point.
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
        // Servers bind without waiting for the backup copy. It runs on
        // its own thread, as the window's does, and snapshots through
        // the backup API, so writes racing it leave a consistent
        // package and a stale stamp simply re-exports next launch.
        spawn_launch_backup(config.clone(), paths.clone());
    } else if !window
        && backup_needed(cli.command.as_ref())
        && let Err(error) = backup::at_launch(config, &paths)
    {
        eprintln!("ranki: backup: {error}");
    }
    let json = cli.json;
    let (command, mut run) = setup_sync_run(cli, config, transport, paths)?;
    let result = dispatch_command(command, &mut run, config, transport, json);
    finish_sync_run(run, transport, result)
}
/// Runs the launch backup on its own thread for the servers, which
/// bind without waiting for the copy.
fn spawn_launch_backup(config: config::Config, paths: ranki_model::DataPaths) {
    thread::spawn(move || {
        if let Err(error) = backup::at_launch(&config, &paths) {
            eprintln!("ranki: backup: {error}");
        }
    });
}

/// Settings, credentials, and sync state for the command being run.
#[expect(
    clippy::struct_excessive_bools,
    reason = "startup and shutdown flags are independent inputs"
)]
pub struct SyncRun {
    pub settings: config::Settings,
    pub final_settings: config::Settings,
    pub auth: Option<sync::SyncAuth>,
    startup_sync: Option<SyncOutcome>,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    shutdown_allowed: bool,
    #[cfg(feature = "desktop")]
    pub defer_startup_sync: bool,
    pub restore_command: bool,
    /// The state of the package this command imports, before the import read
    /// it, so the link it records describes the bytes the collection holds.
    pub import_state: Option<PackageState>,
    /// What the linked packages did, as the window's first toast says it.
    #[cfg(feature = "desktop")]
    pub shared_update: Option<String>,
    pub import_snapshot: Option<ImportSnapshot>,
    pub json: bool,
    /// The window uploads the session from its own process after it closes.
    after_quit: bool,
}

/// Applies newer copies of linked packages for commands that can change the
/// collection, and returns the line the window shows when it opens.
///
/// `import` is left alone: it merges a package itself, and its own flags decide
/// whether note text moves, so an automatic pass before it would overrule them.
fn linked_update(
    command: &Command,
    settings: &config::Settings,
) -> Option<String> {
    // Linked packages are local files: applying them needs no sync
    // eligibility, so the connect server takes them even though it
    // skips automatic sync.
    if (automatic_sync_allowed(command)
        || matches!(command, Command::Connect { .. }))
        && !matches!(command, Command::Import { .. })
    {
        update_once(settings)
    } else {
        None
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "CLI setup takes the injected transport, config, and paths"
)]
#[cfg_attr(
    feature = "desktop",
    expect(
        clippy::excessive_nesting,
        reason = "GUI defaults add one more nested branch"
    )
)]
fn setup_sync_run(
    cli: Cli,
    config: &mut config::Config,
    transport: &mut dyn SyncTransport,
    paths: ranki_model::DataPaths,
) -> CliResult<(Command, SyncRun)> {
    if cli.no_sync && matches!(&cli.command, Some(Command::Sync { .. })) {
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
    let mut settings = config::resolve_settings(&cli, config, paths);
    let endpoint = settings
        .sync
        .endpoint
        .clone()
        .unwrap_or_else(|| ranki_sync::DEFAULT_ENDPOINT.to_owned());
    if let Err(error) =
        ranki_sync::set_endpoint(&settings.paths.sync_state, &endpoint)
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
    let json = cli.json;
    let collection_path = settings.paths.collection.as_path();
    #[cfg(feature = "desktop")]
    let command = cli.command.unwrap_or(Command::Gui {
        rune_args: Vec::new(),
    });
    #[cfg(not(feature = "desktop"))]
    let command = cli.command.unwrap_or(Command::Decks);
    let (import_snapshot, import_kind, import_state) =
        if let Command::Import { package, yes, .. } = &command {
            // The link records the file the import read, so the state is taken
            // before the copy rather than from whatever is there afterwards.
            let state = package_state(package);
            // The staged copy is what dispatch reads, so classifying and
            // extracting cannot act on two different archives.
            let snapshot = ImportSnapshot::stage(package)?;
            let detected = detect_package_kind(snapshot.path())?;
            let kind = match detected {
                PackageKind::Colpkg if !yes => {
                    return Err(CliError::Message(format!(
                        "import: replacing {} requires --yes; a backup of the previous collection is created automatically",
                        collection_path.display()
                    )));
                }
                PackageKind::Unknown if has_colpkg_extension(package) => {
                    if *yes {
                        PackageKind::Colpkg
                    } else {
                        return Err(CliError::Message(format!(
                            "import: cannot determine the kind of {}; use --yes to restore it as a colpkg backup",
                            package.display()
                        )));
                    }
                }
                PackageKind::Apkg
                | PackageKind::Colpkg
                | PackageKind::Unknown => detected,
            };
            (Some(snapshot), kind, state)
        } else {
            (None, PackageKind::Unknown, None)
        };
    // Newer copies of linked packages merge before the startup sync, so one
    // sync carries them to every other machine.
    #[cfg(feature = "desktop")]
    let shared_update = linked_update(&command, &settings);
    #[cfg(not(feature = "desktop"))]
    linked_update(&command, &settings);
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
    let defer_startup_sync = matches!(&command, Command::Gui { .. })
        && sync::hand_key_to_window(&settings, auth.as_ref());
    #[cfg(not(feature = "desktop"))]
    let defer_startup_sync = false;

    let startup_sync_result = Arc::new(Mutex::new(None::<SyncOutcome>));
    let (startup_sync, startup_auth_failed) =
        if should_startup_sync(auto_sync, defer_startup_sync) {
            sync_once_and_warn(transport, &settings, auth.as_ref(), true)
        } else {
            (None, false)
        };
    if startup_auth_failed && let Ok(mut guard) = startup_sync_result.lock() {
        *guard = Some(SyncOutcome::RetryLater {
            reason: SyncError::Auth.to_string(),
        });
    }
    let shutdown_allowed = auto_sync && !startup_auth_failed;
    if startup_sync.is_some() {
        maybe_optimize(config, &settings);
        config::apply_scheduler_settings(&mut settings, config);
    }
    let final_settings = settings.clone();
    #[cfg(feature = "desktop")]
    let after_quit = matches!(&command, Command::Gui { .. });
    #[cfg(not(feature = "desktop"))]
    let after_quit = false;
    let restore_command = import_kind == PackageKind::Colpkg;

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
            defer_startup_sync,
            restore_command,
            import_state,
            #[cfg(feature = "desktop")]
            shared_update,
            import_snapshot,
            json,
            after_quit,
        },
    ))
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
        && !run.restore_command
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
    if shutdown_sync && startup_settled {
        if run.after_quit {
            sync::after_quit(&run.final_settings);
        } else {
            let _ = sync_once_and_warn(
                transport,
                &run.final_settings,
                shutdown_auth.as_ref(),
                true,
            );
        }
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
            | Command::Decks
            | Command::Due { .. }
            | Command::Search { .. }
            | Command::Show { .. }
            | Command::Models
            | Command::Stats { .. }
            | Command::DeckLimits {
                new: None,
                reviews: None,
                ..
            }
            | Command::Rollover { set: None }
    )
}

/// The launch backup copies the collection before a command can write to it.
/// Read-only commands never write, so they skip the stamp check entirely.
/// The servers take the same backup on a background thread instead
/// (see `run_with_sync`), so binding never waits for the copy.
pub const fn backup_needed(command: Option<&Command>) -> bool {
    #[cfg(feature = "desktop")]
    if matches!(command, Some(Command::Gui { .. })) {
        return false;
    }
    !matches!(
        command,
        None | Some(
            Command::Decks
                | Command::Due { .. }
                | Command::Search { .. }
                | Command::Show { .. }
                | Command::Models
                | Command::Stats { .. }
                | Command::DeckLimits {
                    new: None,
                    reviews: None,
                    ..
                }
                | Command::Rollover { set: None }
                | Command::Sync { status: true, .. }
        )
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "the transport, settings, credentials, and warning flag are distinct inputs"
)]
fn sync_once_and_warn(
    transport: &mut dyn SyncTransport,
    settings: &config::Settings,
    auth: Option<&sync::SyncAuth>,
    warn: bool,
) -> (Option<SyncOutcome>, bool) {
    match sync::sync_once(sync::TransportRef(transport), settings, auth) {
        Ok(outcome) => {
            if warn {
                sync::warn_outcome(&outcome);
            }
            (Some(outcome), false)
        }
        Err(error) => {
            let auth_failed = matches!(error, SyncError::Auth);
            if warn {
                eprintln!("ranki: sync: {error}");
            }
            (None, auth_failed)
        }
    }
}

/// The window runs its own background sync when its credentials are in the state file.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "auto-sync and deferred startup are separate inputs"
)]
pub const fn should_startup_sync(auto_sync: bool, deferred: bool) -> bool {
    auto_sync && !deferred
}

/// Runs the auto-optimize pass and writes the config when it fitted weights.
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

/// Prints collection scheduling warnings once per process.
///
/// Startup sync and the window background fit both reach the optimize pass,
/// and neither should repeat the same lines.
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

/// Runs the auto-optimize pass, reporting whether it fitted new weights.
///
/// The caller decides when the fitted config reaches the disk, so a window can
/// commit it under its own lock.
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
    use std::fs;

    use super::run_with_sync;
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
        let mut seed = ranki_sync::SyncClient::new(
            MockTransport::new()
                .with_response(SyncMethod::Meta, remote_meta())
                .with_response(SyncMethod::Upload, uploaded())
                .with_response(SyncMethod::Meta, remote_meta_after_upload()),
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
        )
        .unwrap();
        seed.full_upload().unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, remote_meta())
            .with_response(SyncMethod::Meta, remote_meta())
            .with_response(SyncMethod::Meta, remote_meta());
        let sync_state = paths.sync_state.clone();
        let next_paths = paths.clone();
        let mut config = ranki_model::Config::default();
        config.sync.enabled = true;
        config.scheduler.auto_optimize = false;
        let cli =
            parse(&["ranki", "import", package.to_str().unwrap(), "--yes"]);
        run_with_sync(cli, &mut config, &mut transport, paths).unwrap();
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
        let mut next_config = config.clone();
        run_with_sync(
            parse(&["ranki", "deck-create", "After Restore"]),
            &mut next_config,
            &mut next_transport,
            next_paths,
        )
        .unwrap();
        assert!(
            !next_transport
                .requests()
                .iter()
                .any(|request| request.method == SyncMethod::Upload)
        );
    }
}
