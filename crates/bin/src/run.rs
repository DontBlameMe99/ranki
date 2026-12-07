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
    let mut transport = sync::lazy_http_transport(&config);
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
    if !window && let Err(error) = backup::at_launch(config, &paths) {
        eprintln!("ranki: backup: {error}");
    }
    let json = cli.json;
    let (command, mut run) = setup_sync_run(cli, config, transport, paths)?;
    let result = dispatch_command(command, &mut run, config, transport, json);
    finish_sync_run(run, transport, result)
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
    if automatic_sync_allowed(command)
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
    let (auth, auto_sync_enabled) =
        sync::startup_credentials(&settings, manual_sync);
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
            | Command::Check
            | Command::Shared { .. }
            | Command::Sync { status: true, .. }
            | Command::Decks
            | Command::Due { .. }
            | Command::Search { .. }
            | Command::Show { .. }
            | Command::CardInfo { .. }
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

/// Runs the auto-optimize pass, reporting whether it fitted new weights.
///
/// The caller decides when the fitted config reaches the disk, so a window can
/// commit it under its own lock.
pub fn optimize_pass(
    config: &mut config::Config,
    settings: &config::Settings,
) -> bool {
    if !config.scheduler.auto_optimize {
        return false;
    }
    let Ok(now) = now_secs() else {
        return false;
    };
    if !settings.paths.collection.exists() {
        return false;
    }
    let Ok(collection) = Collection::open(&settings.paths.collection) else {
        eprintln!("ranki: auto-optimize: cannot open the collection");
        return false;
    };
    let before = config.scheduler.clone();
    let Ok(timing) = collection.timing(now) else {
        eprintln!("ranki: auto-optimize: cannot read collection timing");
        return false;
    };
    optimize::maybe_auto_optimize(&collection, config, &timing);
    config.scheduler != before
}

#[cfg(test)]
mod tests {
    use ranki_format::export_apkg;
    use ranki_format::export_colpkg;
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    #[cfg(unix)]
    use ranki_model::config::parse as parse_config;
    use ranki_storage::Collection;
    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::Duration;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    use super::run_with_sync;
    use super::should_startup_sync;
    use crate::cli::Command;
    use crate::store::now_secs;
    use crate::store::open_or_create;
    use crate::test_cli::parse;

    fn uploaded() -> MockResponse {
        MockResponse::ok_bytes(b"OK".to_vec()).unwrap()
    }

    fn remote_meta() -> MockResponse {
        remote_meta_with_usn(1)
    }

    /// Metadata reported after an upload stamped the collection with USN 2.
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
    fn gui_startup_defers_auto_sync_to_the_window() {
        assert!(should_startup_sync(true, false));
        assert!(!should_startup_sync(true, true));
        assert!(!should_startup_sync(false, false));
    }

    #[test]
    fn auto_sync_runs_at_startup_and_rereads_state_after_the_command() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(open_or_create(&paths.collection).is_ok());
        let mut config = ranki_model::Config::default();
        config.sync.enabled = true;
        config.scheduler.auto_optimize = false;
        let state = serde_json::json!({
            "version": 1,
            "endpoint": ranki_sync::DEFAULT_ENDPOINT,
            "host_key": "stored-hkey",
            "last_mod": null,
            "last_usn": 0,
            "last_media_usn": 0,
            "last_success": null,
            "failures": 0,
        });
        fs::write(&paths.sync_state, state.to_string()).unwrap();
        let response = MockResponse::ok_json(&serde_json::json!({
            "mod": 1_700_000_000_000_i64,
            "scm": 1_700_000_000_000_i64,
            "usn": 7,
            "ts": now_secs().unwrap(),
            "empty": true,
        }))
        .unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, response.clone())
            .with_response(SyncMethod::Meta, response);
        let cli = parse(&["ranki", "deck-create", "Startup Deck"]);
        run_with_sync(cli, &mut config, &mut transport, paths).unwrap();
        assert_eq!(transport.request_count(), 2);
        assert_eq!(
            transport
                .requests()
                .iter()
                .map(|request| request.method)
                .collect::<Vec<_>>(),
            vec![SyncMethod::Meta, SyncMethod::Meta]
        );
    }
    #[test]
    fn failed_startup_sync_does_not_retry_at_shutdown() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(open_or_create(&paths.collection).is_ok());
        let mut config = ranki_model::Config::default();
        config.sync.enabled = true;
        config.scheduler.auto_optimize = false;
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
                "failures": 0
            })
            .to_string(),
        )
        .unwrap();
        let mut transport = MockTransport::new()
            .with_failure(SyncMethod::Meta, ranki_sync::SyncError::Timeout)
            .with_retry_policy(ranki_sync::RetryPolicy {
                retries: 2,
                backoff: Duration::ZERO,
            });

        run_with_sync(
            parse(&["ranki", "deck-create", "Retry Deck"]),
            &mut config,
            &mut transport,
            paths,
        )
        .unwrap();

        assert_eq!(transport.request_count(), 3);
    }

    #[test]
    fn auto_sync_uploads_at_shutdown_after_a_command_changes_the_collection() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(open_or_create(&paths.collection).is_ok());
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
            .with_response(SyncMethod::Upload, uploaded())
            .with_response(SyncMethod::Meta, remote_meta_after_upload());
        let mut config = ranki_model::Config::default();
        config.sync.enabled = true;
        config.scheduler.auto_optimize = false;
        let cli = parse(&[
            "ranki",
            "add-note",
            "--model",
            "Basic",
            "--deck",
            "1",
            "--field",
            "Question?",
            "--field",
            "Answer!",
        ]);
        run_with_sync(cli, &mut config, &mut transport, paths).unwrap();
        let methods: Vec<_> = transport
            .requests()
            .iter()
            .map(|request| request.method)
            .collect();
        assert_eq!(
            methods,
            vec![
                SyncMethod::Meta,
                SyncMethod::Meta,
                SyncMethod::Upload,
                SyncMethod::Meta,
            ]
        );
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

    #[test]
    fn sync_disabled_commands_never_use_the_transport() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(open_or_create(&paths.collection).is_ok());
        let mut config = ranki_model::Config::default();
        fs::write(
            &paths.sync_state,
            r#"{"version":1,"host_key":"stored-hkey"}"#,
        )
        .unwrap();
        let mut transport = MockTransport::new();
        let cli = parse(&["ranki", "decks"]);
        run_with_sync(cli, &mut config, &mut transport, paths).unwrap();
        assert_eq!(transport.request_count(), 0);
    }

    #[test]
    fn data_layout_is_separate_from_anki() {
        let paths = ranki_model::DataPaths::new("/app-data");
        assert_eq!(paths.collection, Path::new("/app-data/collection.anki2"));
        assert_eq!(paths.media_dir, Path::new("/app-data/collection.media"));
        assert_eq!(paths.sync_state, Path::new("/app-data/ranki-sync.json"));
    }

    #[test]
    fn sync_full_commands_require_yes() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        for args in [
            ["ranki", "sync", "--full-upload"],
            ["ranki", "sync", "--full-download"],
        ] {
            let cli = parse(&args);
            let error =
                run_with_sync(cli, &mut config, &mut transport, paths.clone())
                    .unwrap_err();
            assert!(error.to_string().contains("--yes"), "{error}");
        }
        assert_eq!(transport.request_count(), 0);
        let cli = parse(&["ranki", "sync", "--full-upload", "--yes"]);
        assert!(matches!(
            cli.command,
            Some(Command::Sync {
                full_upload: true,
                yes: true,
                ..
            })
        ));
    }
    #[cfg(unix)]
    #[test]
    fn key_file_enables_startup_and_shutdown_sync() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(open_or_create(&paths.collection).is_ok());
        let key_file = directory.path().join("hkey");
        fs::write(&key_file, "test-hkey").unwrap();
        fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600))
            .unwrap();
        let text = format!("[sync]\nkey_file = '{}'\n", key_file.display());
        let mut config = parse_config(&text);
        config.scheduler.auto_optimize = false;
        let response = MockResponse::ok_json(&serde_json::json!({
            "mod": 1_700_000_000_000_i64,
            "scm": 1_700_000_000_000_i64,
            "usn": 7,
            "ts": now_secs().unwrap(),
            "empty": true,
        }))
        .unwrap();
        let mut transport = MockTransport::new()
            .with_response(SyncMethod::Meta, response.clone())
            .with_response(SyncMethod::Meta, response);

        run_with_sync(
            parse(&["ranki", "deck-create", "Synced Deck"]),
            &mut config,
            &mut transport,
            paths.clone(),
        )
        .unwrap();

        assert_eq!(transport.request_count(), 2);
        assert!(
            ranki_sync::SyncState::load(&paths.sync_state)
                .unwrap()
                .last_success
                .is_some()
        );
    }

    #[cfg(unix)]
    #[test]
    fn cli_sync_command_uses_the_injected_transport() {
        let directory = tempfile::tempdir().unwrap();
        let key_file = directory.path().join("hkey");
        fs::write(&key_file, "test-hkey").unwrap();
        fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600))
            .unwrap();
        let mut config = ranki_model::Config::default();
        config.sync.key_file = Some(key_file.to_string_lossy().into_owned());
        let paths = ranki_model::DataPaths::new(directory.path());
        let cli = parse(&["ranki", "sync", "--status"]);
        let now = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        )
        .unwrap_or(0);
        let mut transport = MockTransport::new().with_response(
            SyncMethod::Meta,
            MockResponse::ok_json(&serde_json::json!({
                "mod": 1, "scm": 1, "usn": 1, "ts": now, "empty": true,
            }))
            .unwrap(),
        );
        run_with_sync(cli, &mut config, &mut transport, paths.clone()).unwrap();
        assert_eq!(transport.request_count(), 1);
        assert_eq!(transport.requests()[0].method, SyncMethod::Meta);
        assert!(paths.sync_state.is_file());
    }

    #[test]
    fn automatic_sync_excludes_mcp_check_and_sync_status() {
        assert!(!super::automatic_sync_allowed(&Command::Mcp));
        assert!(!super::automatic_sync_allowed(&Command::Check));
        assert!(!super::automatic_sync_allowed(
            &parse(&["ranki", "sync", "--status"]).command.unwrap()
        ));
        assert!(super::automatic_sync_allowed(
            &parse(&["ranki", "sync"]).command.unwrap()
        ));
        #[cfg(feature = "desktop")]
        assert!(super::automatic_sync_allowed(&Command::Gui {
            rune_args: Vec::new(),
        }));
    }

    #[test]
    fn automatic_sync_excludes_read_only_commands_and_keeps_mutating_commands()
    {
        let read_only: &[&[&str]] = &[
            &["ranki", "decks"],
            &["ranki", "due"],
            &["ranki", "search", "front"],
            &["ranki", "show", "1"],
            &["ranki", "card-info", "1"],
            &["ranki", "models"],
            &["ranki", "stats"],
            &["ranki", "deck-limits", "Default"],
            &["ranki", "rollover"],
        ];
        for args in read_only {
            let command = parse(args).command.expect("subcommand");
            assert!(
                !super::automatic_sync_allowed(&command),
                "{}",
                args.join(" ")
            );
        }

        let allowed: &[&[&str]] = &[
            &["ranki", "deck-create", "Study"],
            &["ranki", "deck-rename", "1", "Renamed"],
            &["ranki", "deck-remove", "1"],
            &["ranki", "card-suspend", "1"],
            &["ranki", "card-unsuspend", "1"],
            &["ranki", "card-move", "1", "--deck", "Study"],
            &["ranki", "card-delete", "1"],
            &["ranki", "note-delete", "1"],
            &[
                "ranki", "add-note", "--model", "1", "--deck", "1", "--field",
                "front", "--field", "back",
            ],
            &["ranki", "note-edit", "1", "--field", "front"],
            &["ranki", "answer", "1", "good"],
            &["ranki", "import", "backup.apkg"],
            &["ranki", "export", "backup.apkg"],
            &["ranki", "export-colpkg", "backup.colpkg"],
            &["ranki", "connect"],
            &["ranki", "rollover", "--set", "9"],
            &["ranki", "deck-limits", "Default", "--new", "5"],
            &["ranki", "deck-limits", "Default", "--reviews", "5"],
        ];
        for args in allowed {
            let command = parse(args).command.expect("subcommand");
            assert!(
                super::automatic_sync_allowed(&command),
                "{}",
                args.join(" ")
            );
        }
    }

    fn seeded_package_source(path: &Path) {
        let mut store = Collection::create(path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["package front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }

    #[test]
    fn colpkg_restore_requires_yes_from_package_contents() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        assert_eq!(
            super::detect_package_kind(&package).unwrap(),
            super::PackageKind::Colpkg
        );

        let cli = parse(&["ranki", "import", package.to_str().unwrap()]);
        assert!(matches!(
            cli.command,
            Some(Command::Import { yes: false, .. })
        ));
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        let message =
            run_with_sync(cli, &mut config, &mut transport, paths.clone())
                .unwrap_err()
                .to_string();
        assert!(message.contains("--yes"), "{message}");
        assert!(
            message.contains(&paths.collection.display().to_string()),
            "{message}"
        );
        assert!(message.contains("backup"), "{message}");
        assert!(!paths.collection.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_data_dir_does_not_block_startup() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_path_buf();
        let paths = ranki_model::DataPaths::new(&root);
        assert!(open_or_create(&paths.collection).is_ok());
        let mut config = ranki_model::Config::default();
        config.scheduler.auto_optimize = false;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();

        let cli = parse(&["ranki", "decks"]);
        let result =
            run_with_sync(cli, &mut config, &mut MockTransport::new(), paths);

        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_ok(), "{result:?}");
        assert!(!root.join("ranki_latest.colpkg").exists());
    }

    #[test]
    fn renamed_colpkg_still_requires_yes() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("renamed.apkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        assert!(!super::has_colpkg_extension(&package));
        assert_eq!(
            super::detect_package_kind(&package).unwrap(),
            super::PackageKind::Colpkg
        );

        let cli = parse(&["ranki", "import", package.to_str().unwrap()]);
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        let error =
            run_with_sync(cli, &mut config, &mut transport, paths.clone())
                .unwrap_err();
        assert!(error.to_string().contains("--yes"), "{error}");
        assert!(!paths.collection.exists());
    }

    #[test]
    fn apkg_named_colpkg_merges_from_detected_kind() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("merge.colpkg");
        export_apkg(&source, &paths.media_dir, &package).unwrap();
        assert!(super::has_colpkg_extension(&package));
        assert_eq!(
            super::detect_package_kind(&package).unwrap(),
            super::PackageKind::Apkg
        );

        let cli = parse(&["ranki", "import", package.to_str().unwrap()]);
        assert!(matches!(
            cli.command,
            Some(Command::Import { yes: false, .. })
        ));
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        run_with_sync(cli, &mut config, &mut transport, paths.clone()).unwrap();

        let store = Collection::open(&paths.collection).unwrap();
        assert_eq!(store.find_cards("package front").unwrap().len(), 1);
    }

    #[test]
    fn marker_free_colpkg_restores_with_yes() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let marked = directory.path().join("marked.colpkg");
        export_colpkg(&source, &paths.media_dir, &marked).unwrap();

        let mut bytes = fs::read(&marked).unwrap();
        let kind_name = b".ranki-colpkg";
        let replacement = b"legacy-pkg!!!";
        let positions: Vec<usize> = bytes
            .windows(kind_name.len())
            .enumerate()
            .filter_map(|(index, window)| {
                (window == kind_name).then_some(index)
            })
            .collect();
        assert_eq!(positions.len(), 2);
        for position in positions {
            bytes[position..position + kind_name.len()]
                .copy_from_slice(replacement);
        }
        let package = directory.path().join("old.colpkg");
        fs::write(&package, bytes).unwrap();
        assert_eq!(
            super::detect_package_kind(&package).unwrap(),
            super::PackageKind::Unknown
        );

        let cli = parse(&["ranki", "import", package.to_str().unwrap()]);
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        let error =
            run_with_sync(cli, &mut config, &mut transport, paths.clone())
                .unwrap_err();
        assert!(error.to_string().contains("--yes"), "{error}");
        assert!(!paths.collection.exists());

        let cli =
            parse(&["ranki", "import", package.to_str().unwrap(), "--yes"]);
        run_with_sync(cli, &mut config, &mut transport, paths.clone()).unwrap();
        let store = Collection::open(&paths.collection).unwrap();
        assert_eq!(store.find_cards("package front").unwrap().len(), 1);
    }

    #[test]
    fn read_commands_reject_missing_collection_without_creating_it() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let mut transport = MockTransport::new();
        for args in [
            &["ranki", "decks"][..],
            &["ranki", "due"],
            &["ranki", "search", "front"],
            &["ranki", "show", "1"],
            &["ranki", "card-info", "1"],
            &["ranki", "stats"],
            &["ranki", "models"],
        ] {
            let mut config = ranki_model::Config::default();
            let error = run_with_sync(
                parse(args),
                &mut config,
                &mut transport,
                paths.clone(),
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("cannot open collection"),
                "{error}"
            );
            assert!(!paths.collection.exists());
        }
        assert_eq!(transport.request_count(), 0);
    }

    #[test]
    fn answer_requires_an_existing_collection() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        let error = run_with_sync(
            parse(&["ranki", "answer", "1", "3"]),
            &mut config,
            &mut transport,
            paths.clone(),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("cannot open collection"),
            "{error}"
        );
        assert!(!paths.collection.exists());
    }

    #[test]
    fn sync_command_rejects_no_sync() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let mut config = ranki_model::Config::default();
        let mut transport = MockTransport::new();
        let cli = parse(&["ranki", "--no-sync", "sync"]);
        let error =
            run_with_sync(cli, &mut config, &mut transport, paths).unwrap_err();
        assert!(error.to_string().contains("--no-sync"), "{error}");
        assert_eq!(transport.request_count(), 0);
    }

    #[test]
    fn failed_card_mutations_leave_the_collection_absent() {
        let commands: &[&[&str]] = &[
            &["ranki", "card-suspend", "7"],
            &["ranki", "card-unsuspend", "7"],
            &["ranki", "card-move", "7", "--deck", "Study"],
            &["ranki", "card-delete", "7"],
            &["ranki", "note-delete", "8"],
        ];
        for args in commands {
            let directory = tempfile::tempdir().unwrap();
            let paths = ranki_model::DataPaths::new(directory.path());
            let mut config = ranki_model::Config::default();
            let mut transport = MockTransport::new();
            let error = run_with_sync(
                parse(args),
                &mut config,
                &mut transport,
                paths.clone(),
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("cannot open collection"),
                "{error}"
            );
            assert!(!paths.collection.exists(), "{args:?}");
        }
    }
}
