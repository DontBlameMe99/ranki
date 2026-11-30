//! One command line session: local state, the sync that surrounds a command,
//! and the auto-optimize step after collection changes.

use ranki_storage::Collection;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;
use std::env;
use std::sync::Arc;
use std::sync::Mutex;

use crate::CliError;
use crate::CliResult;
use crate::cli::Cli;
use crate::cli::Command;
use crate::commands::package::is_colpkg;
use crate::config;
use crate::dispatch::dispatch_command;
use crate::optimize;
use crate::store::now_secs;
use crate::sync;

pub fn run(cli: Cli) -> CliResult<()> {
    let mut config = config::load();
    #[cfg(feature = "desktop")]
    config::load_ui_state().apply_to_config(&mut config);
    let mut transport = sync::lazy_http_transport(&config);
    let data_dir = cli
        .data_dir
        .clone()
        .or_else(|| {
            config::data_dir_path(
                env::var_os("RANKI_DATA_DIR").as_deref(),
                env::var_os("XDG_DATA_HOME").as_deref(),
                env::var_os("HOME").as_deref(),
            )
        })
        .ok_or_else(|| {
            CliError::Message(
                "cannot resolve Ranki's data directory; set RANKI_DATA_DIR or HOME"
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
    restore_command: bool,
    warn_shutdown_sync: bool,
}

#[expect(
    clippy::too_many_arguments,
    reason = "CLI setup takes the injected transport, config, and paths"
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
    let settings = config::resolve_settings(&cli, config, paths);
    let manual_sync = matches!(&cli.command, Some(Command::Sync { .. }));
    let (auth, auto_sync_enabled) =
        sync::startup_credentials(&settings, manual_sync);
    let auto_sync =
        auto_sync_enabled && automatic_sync_allowed(cli.command.as_ref());

    #[cfg(feature = "desktop")]
    let command = cli.command.unwrap_or(Command::Gui {
        rune_args: Vec::new(),
    });
    #[cfg(not(feature = "desktop"))]
    let command = cli.command.unwrap_or(Command::Decks);
    #[cfg(feature = "desktop")]
    let defer_startup_sync = matches!(&command, Command::Gui { .. })
        && auth.is_none()
        && sync::has_stored_key(&settings);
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
    }
    let final_settings = settings.clone();
    #[cfg(feature = "desktop")]
    let warn_shutdown_sync = !matches!(&command, Command::Gui { .. });
    #[cfg(not(feature = "desktop"))]
    let warn_shutdown_sync = true;
    let restore_command = matches!(&command, Command::Import { package, .. } if is_colpkg(package));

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
            warn_shutdown_sync,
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
        let _ = sync_once_and_warn(
            transport,
            &run.final_settings,
            shutdown_auth.as_ref(),
            run.warn_shutdown_sync,
        );
    }
    result
}

pub const fn automatic_sync_allowed(command: Option<&Command>) -> bool {
    !matches!(command, Some(Command::Mcp | Command::Check))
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

pub fn maybe_optimize(
    config: &mut config::Config,
    settings: &config::Settings,
) {
    if !config.scheduler.auto_optimize {
        return;
    }
    let Ok(now) = now_secs() else {
        return;
    };
    if !settings.paths.collection.exists() {
        return;
    }
    let Ok(collection) = Collection::open(&settings.paths.collection) else {
        eprintln!("ranki: auto-optimize: cannot open the collection");
        return;
    };
    let before = config.clone();
    let Ok(timing) = collection.timing(now) else {
        eprintln!("ranki: auto-optimize: cannot read collection timing");
        return;
    };
    optimize::maybe_auto_optimize(&collection, config, &timing);
    if *config != before
        && let Err(error) = config::save(config)
    {
        eprintln!("ranki: config: cannot save: {error}");
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use ranki_format::export_colpkg;
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    #[cfg(unix)]
    use ranki_model::config::parse as parse_config;
    use ranki_storage::Collection;
    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;
    use std::ffi::OsStr;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::Duration;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    use super::automatic_sync_allowed;
    use super::run_with_sync;
    use super::should_startup_sync;
    use crate::cli::Cli;
    use crate::cli::Command;
    use crate::config::data_dir_path;
    use crate::store::now_secs;
    use crate::store::open_or_create;

    fn uploaded() -> MockResponse {
        MockResponse::ok_bytes(b"OK".to_vec()).unwrap()
    }

    fn remote_meta() -> MockResponse {
        MockResponse::ok_json(&serde_json::json!({
            "mod": 1_700_000_000_000_i64,
            "scm": 1_700_000_000_000_i64,
            "usn": 1,
            "ts": now_secs().unwrap(),
            "empty": false,
            "cont": true,
        }))
        .unwrap()
    }

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{error}"))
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
            "last_scm": 1_700_000_000_000_i64,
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
        let cli = parse(&["ranki", "decks"]);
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
                "last_scm": 1_700_000_000_000_i64,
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
            parse(&["ranki", "decks"]),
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
                "last_scm": null,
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
                .with_response(SyncMethod::Upload, uploaded())
                .with_response(SyncMethod::Meta, remote_meta()),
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
            .with_response(SyncMethod::Meta, remote_meta());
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
        {
            let mut store = Collection::create(&source).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["restore me".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({
                "version": 1,
                "endpoint": ranki_sync::DEFAULT_ENDPOINT,
                "host_key": "stored-hkey",
                "last_mod": null,
                "last_scm": null,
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
                .with_response(SyncMethod::Upload, uploaded())
                .with_response(SyncMethod::Meta, remote_meta()),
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
        let cli = parse(&["ranki", "import", package.to_str().unwrap()]);
        run_with_sync(cli, &mut config, &mut transport, paths).unwrap();
        assert!(
            !transport
                .requests()
                .iter()
                .any(|request| request.method == SyncMethod::Upload)
        );
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&sync_state).unwrap()).unwrap();
        assert_eq!(state["last_scm"], 0);
        assert_eq!(state["last_local_mod"], 0);

        let mut next_transport =
            MockTransport::new().with_response(SyncMethod::Meta, remote_meta());
        let mut next_config = config.clone();
        run_with_sync(
            parse(&["ranki", "decks"]),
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
        let data_dir = data_dir_path(
            Some(OsStr::new("/app-data")),
            Some(OsStr::new("/data")),
            Some(OsStr::new("/home/user")),
        )
        .unwrap();
        assert_eq!(data_dir, Path::new("/app-data"));
        let paths = ranki_model::DataPaths::new(data_dir);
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

    #[test]
    fn mcp_is_excluded_from_automatic_sync() {
        assert!(!automatic_sync_allowed(Some(&Command::Mcp)));
        assert!(automatic_sync_allowed(Some(&Command::Decks)));
        assert!(automatic_sync_allowed(Some(&Command::Sync {
            status: false,
            full_upload: false,
            full_download: false,
            yes: false,
        })));
        assert!(automatic_sync_allowed(None));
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
            parse(&["ranki", "decks"]),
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
}
