#![cfg(not(any(target_os = "android", target_os = "ios")))]

//! Command line entry point for Ranki.

mod cli;
mod commands;
mod config;
mod connect;
mod error;
mod mcp;
mod optimize;
mod output;
mod run;
mod store;
mod sync;

use clap::Parser;
use std::env;
use std::io;
use std::process::ExitCode;
use thiserror::Error;

use crate::cli::Cli;
use crate::run::run_with_sync;

/// Errors surfaced by the binary and its two built-in interfaces.
#[derive(Debug, Error)]
pub(crate) enum CliError {
    #[error("{0}")]
    Message(String),
    #[error("storage: {0}")]
    Store(#[from] ranki_model::StoreError),
    #[error("format: {0}")]
    Format(#[from] ranki_format::FormatError),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] io::Error),
}

impl From<CliError> for String {
    fn from(error: CliError) -> Self {
        error.to_string()
    }
}

pub(crate) type CliResult<T> = Result<T, CliError>;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .without_time()
        .init();
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ranki: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> CliResult<()> {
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

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::Duration;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    use clap::Parser;
    use ranki_format::export_colpkg;
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    #[cfg(unix)]
    use ranki_model::config::parse as parse_config;
    use ranki_model::occlusion::occlusion_field;
    use ranki_storage::Collection;
    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;
    use serde_json::json;

    use crate::cli::Cli;
    use crate::cli::Command;
    use crate::cli::DeckRef;
    use crate::cli::ModelRef;
    use crate::cli::parse_rating;
    use crate::commands::occlusion::parse_rect;
    use crate::commands::occlusion::shapes;
    use crate::config::data_dir_path;
    use crate::output::math_error_json;
    use crate::run::automatic_sync_allowed;
    use crate::run::run_store_command;
    use crate::run::run_with_sync;
    use crate::run::should_startup_sync;
    use crate::store::now_secs;
    use crate::store::open_or_create;
    use ranki_model::Rating;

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

    #[cfg(feature = "desktop")]
    #[test]
    fn gui_accepts_rune_flags_after_a_double_dash() {
        let cli = parse(&[
            "ranki", "gui", "--", "--snap", "out.png", "--size", "390x844",
        ]);
        assert!(matches!(
            cli.command,
            Some(Command::Gui { rune_args })
                if rune_args == ["--snap", "out.png", "--size", "390x844"]
        ));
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
    fn no_subcommand_selects_the_default_command() {
        #[cfg(feature = "desktop")]
        assert!(matches!(
            parse(&["ranki"]).command,
            None | Some(Command::Gui { .. })
        ));
        #[cfg(not(feature = "desktop"))]
        assert!(matches!(
            parse(&["ranki"]).command,
            None | Some(Command::Decks)
        ));
    }

    #[test]
    fn only_the_benchmark_collection_flag_parses() {
        assert!(
            Cli::try_parse_from([
                "ranki",
                "--collection",
                "/tmp/demo.anki2",
                "decks"
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from(["ranki", "mcp", "--media-dir", "/tmp/media"])
                .is_err()
        );
    }

    #[test]
    fn add_note_collects_repeated_fields_and_tags() {
        let cli = parse(&[
            "ranki", "add-note", "--model", "1", "--deck", "2", "--field",
            "front", "--field", "back", "--tag", "one", "--tag", "two",
        ]);
        let Some(Command::AddNote {
            model,
            deck,
            fields,
            tags,
        }) = cli.command
        else {
            panic!("wrong command");
        };
        assert_eq!(model, 1);
        assert_eq!(deck, DeckRef::Id(2, "2".into()));
        assert_eq!(fields, ["front", "back"]);
        assert_eq!(tags, ["one", "two"]);
    }

    #[test]
    fn add_note_accepts_stock_model_names() {
        let cli = parse(&[
            "ranki",
            "add-note",
            "--model",
            "Basic (and reversed card)",
            "--deck",
            "1",
            "--field",
            "front",
            "--field",
            "back",
        ]);
        assert!(matches!(
            cli.command,
            Some(Command::AddNote {
                model: ModelRef::Name(name),
                ..
            }) if name == "Basic (and reversed card)"
        ));
    }

    #[test]
    fn add_image_occlusion_collects_markers_and_fields() {
        let cli = parse(&[
            "ranki",
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            "/tmp/diagram.png",
            "--occlusion",
            "{{c1::image-occlusion:rect:left=.1:top=.2:width=.3:height=.4}}",
            "--occlusion",
            "{{c2::image-occlusion:ellipse:left=.5:top=.6:width=.2:height=.2}}",
            "--header",
            "Diagram",
            "--back-extra",
            "More",
            "--tag",
            "io",
        ]);
        let Some(Command::AddImageOcclusion {
            image,
            occlusions,
            header,
            back_extra,
            tags,
            ..
        }) = cli.command
        else {
            panic!("wrong command");
        };
        assert_eq!(image, Path::new("/tmp/diagram.png"));
        assert_eq!(occlusions.len(), 2);
        assert!(occlusions[1].contains("c2"));
        assert_eq!(header.as_deref(), Some("Diagram"));
        assert_eq!(back_extra.as_deref(), Some("More"));
        assert_eq!(tags, ["io"]);
    }

    #[test]
    fn add_image_occlusion_accepts_rects_and_ellipses() {
        let cli = parse(&[
            "ranki",
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            "/tmp/diagram.png",
            "--rect",
            "0.1,0.2,0.3,0.4",
            "--ellipse",
            "0.5,0.5,0.2,0.2",
            "--rect",
            "0,0,1,1",
        ]);
        let Some(Command::AddImageOcclusion {
            rects,
            ellipses,
            occlusions,
            ..
        }) = cli.command
        else {
            panic!("wrong command");
        };
        assert_eq!(occlusions.len(), 0);
        assert_eq!(rects.len(), 2);
        assert_eq!(ellipses.len(), 1);
        let masks = shapes(&rects, &ellipses);
        assert_eq!(
            occlusion_field(&masks),
            "{{c1::image-occlusion:rect:left=0.1:top=0.2:width=0.3:height=0.4}}<br>\
             {{c2::image-occlusion:rect:left=0:top=0:width=1:height=1}}<br>\
             {{c3::image-occlusion:ellipse:left=0.5:top=0.5:width=0.2:height=0.2}}"
        );
        let parsed =
            ranki_model::parse_image_occlusion_field(&occlusion_field(&masks));
        assert_eq!(parsed.shapes.len(), 3);
        assert_eq!(parsed.shapes[2].ordinals, [3]);
    }

    #[test]
    fn add_image_occlusion_rejects_out_of_range_rects() {
        assert!(parse_rect("0.1,0.2,0.3").is_err());
        assert!(parse_rect("0.1,0.2,0.3,1.4").is_err());
        assert!(parse_rect("0.1,0.2,0,0.3").is_err());
        assert!(parse_rect("left,top,width,height").is_err());
        assert_eq!(
            parse_rect(" 0.25 , 0.5, 0.125, 0.25 ").map(|mask| (
                mask.left,
                mask.top,
                mask.width,
                mask.height
            )),
            Ok((0.25, 0.5, 0.125, 0.25))
        );
    }

    #[test]
    fn add_image_occlusion_needs_markers_or_shapes() {
        assert_eq!(shapes(&[], &[]).len(), 0);
        assert_eq!(occlusion_field(&[]), "");
        assert!(
            Cli::try_parse_from([
                "ranki",
                "add-image-occlusion",
                "--deck",
                "1",
                "--image",
                "/tmp/diagram.png",
            ])
            .is_err()
        );
    }

    #[test]
    fn models_command_is_available() {
        assert!(matches!(
            parse(&["ranki", "models"]).command,
            Some(Command::Models)
        ));
    }

    #[test]
    fn due_accepts_optional_deck_and_limit() {
        let cli = parse(&["ranki", "due", "--deck", "7", "--limit", "5"]);
        assert!(matches!(
            cli.command,
            Some(Command::Due {
                deck: Some(DeckRef::Id(7, _)),
                limit: Some(5),
                ..
            })
        ));
    }

    #[test]
    fn deck_flags_accept_names_as_well_as_ids() {
        let cli = parse(&[
            "ranki",
            "add-note",
            "--model",
            "1",
            "--deck",
            "Study::Languages",
        ]);
        assert!(matches!(
            cli.command,
            Some(Command::AddNote {
                deck: DeckRef::Name(ref name),
                ..
            }) if name == "Study::Languages"
        ));
        let cli = parse(&["ranki", "stats", "--deck", "languages"]);
        assert!(matches!(
            cli.command,
            Some(Command::Stats {
                deck: Some(DeckRef::Name(ref name)),
            }) if name == "languages"
        ));
    }

    #[test]
    fn answer_accepts_digits_and_rating_words() {
        for (input, expected) in [
            ("1", Rating::Again),
            ("2", Rating::Hard),
            ("3", Rating::Good),
            ("4", Rating::Easy),
            ("again", Rating::Again),
            ("hard", Rating::Hard),
            ("GOOD", Rating::Good),
            (" easy ", Rating::Easy),
        ] {
            assert_eq!(parse_rating(input).unwrap(), expected);
        }
        assert!(parse_rating("0").is_err());
        assert!(parse_rating("5").is_err());
        assert!(parse_rating("nope").is_err());
    }

    #[test]
    fn connect_defaults_to_port_8765() {
        let cli = parse(&["ranki", "connect"]);
        assert!(matches!(cli.command, Some(Command::Connect { port: 8765 })));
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
    fn sync_command_parses_escape_hatches() {
        assert!(matches!(
            parse(&["ranki", "sync"]).command,
            Some(Command::Sync {
                status: false,
                full_upload: false,
                full_download: false,
                yes: false,
            })
        ));
        assert!(matches!(
            parse(&["ranki", "sync", "--status"]).command,
            Some(Command::Sync { status: true, .. })
        ));
        assert!(matches!(
            parse(&["ranki", "sync", "--full-upload"]).command,
            Some(Command::Sync {
                full_upload: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&["ranki", "sync", "--full-download"]).command,
            Some(Command::Sync {
                full_download: true,
                ..
            })
        ));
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

    fn store_fixture() -> (tempfile::TempDir, Collection) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        (directory, Collection::create(&path).unwrap())
    }

    fn scheduler() -> ranki_core::FsrsScheduler {
        ranki_core::from_settings(&ranki_model::Settings::default())
    }

    fn first_note_id(store: &Collection) -> ranki_model::Id {
        let card_id = store.find_cards("").unwrap()[0];
        store.card(card_id).unwrap().unwrap().note_id
    }

    fn stored_fields(store: &Collection) -> Vec<String> {
        store.note(first_note_id(store)).unwrap().unwrap().fields
    }

    #[test]
    fn add_note_converts_typst_math_and_preserves_latex_input() {
        let (_directory, mut store) = store_fixture();
        let command = parse(&[
            "ranki", "add-note", "--model", "1", "--deck", "1", "--field",
            "$x^2$", "--field", "Back",
        ])
        .command
        .unwrap();
        run_store_command(
            &mut store,
            command,
            &scheduler(),
            Path::new("unused-media"),
            ranki_model::MathSyntax::Typst,
            false,
        )
        .unwrap();
        assert_eq!(stored_fields(&store), ["\\(x^2\\)", "Back"]);

        let (_directory, mut store) = store_fixture();
        let command = parse(&[
            "ranki", "add-note", "--model", "1", "--deck", "1", "--field",
            "$x^2$", "--field", "Back",
        ])
        .command
        .unwrap();
        run_store_command(
            &mut store,
            command,
            &scheduler(),
            Path::new("unused-media"),
            ranki_model::MathSyntax::Latex,
            false,
        )
        .unwrap();
        assert_eq!(stored_fields(&store), ["$x^2$", "Back"]);
    }

    #[test]
    fn add_note_rejects_unclosed_typst_math_before_writing() {
        let (_directory, mut store) = store_fixture();
        let command = parse(&[
            "ranki", "add-note", "--model", "1", "--deck", "1", "--field",
            "$x^2", "--field", "Back",
        ])
        .command
        .unwrap();
        let error = run_store_command(
            &mut store,
            command,
            &scheduler(),
            Path::new("unused-media"),
            ranki_model::MathSyntax::Typst,
            false,
        )
        .unwrap_err();
        assert!(error.to_string().contains("field 1"), "{error}");
        assert_eq!(store.find_cards("").unwrap().len(), 0);

        let shape = math_error_json(&[ranki_math::FieldError {
            field: 1,
            message: String::from("unclosed math"),
        }]);
        assert_eq!(shape["fields"][0]["field"], json!(1));
        assert_eq!(shape["fields"][0]["message"], json!("unclosed math"));
    }

    #[test]
    fn note_edit_converts_only_edited_math_and_keeps_stored_fields() {
        let (_directory, mut store) = store_fixture();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec![String::from("Front"), String::from("\\[x^2\\]")],
                tags: Vec::new(),
            })
            .unwrap();
        let note_id = first_note_id(&store).to_string();
        let command = parse(&[
            "ranki",
            "note-edit",
            &note_id,
            "--field",
            "$y^2$",
            "--field",
            "$ x^2 $",
        ])
        .command
        .unwrap();
        run_store_command(
            &mut store,
            command,
            &scheduler(),
            Path::new("unused-media"),
            ranki_model::MathSyntax::Typst,
            false,
        )
        .unwrap();
        assert_eq!(stored_fields(&store), ["\\(y^2\\)", "\\[x^2\\]"]);
    }

    #[test]
    fn image_occlusion_converts_math_and_keeps_markers_and_media() {
        let (directory, mut store) = store_fixture();
        let image = directory.path().join("diagram.png");
        fs::write(&image, b"png").unwrap();
        let image_arg = image.to_str().unwrap();
        let command = parse(&[
            "ranki",
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            image_arg,
            "--rect",
            "0.1,0.2,0.3,0.4",
            "--header",
            "$x^2$",
        ])
        .command
        .unwrap();
        run_store_command(
            &mut store,
            command,
            &scheduler(),
            &directory.path().join("media"),
            ranki_model::MathSyntax::Typst,
            false,
        )
        .unwrap();
        let fields = stored_fields(&store);
        assert!(
            fields[0].contains("{{c1::image-occlusion:rect:"),
            "{fields:?}"
        );
        assert_eq!(fields[1], "<img src=\"diagram.png\">");
        assert_eq!(fields[2], "\\(x^2\\)");
    }
}
