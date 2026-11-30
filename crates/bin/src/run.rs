//! Command dispatch, collection access, and sync wiring for the command line.

use ranki_core::FsrsScheduler;
use ranki_format::ExportOptions;
use ranki_model::MathSyntax;
use ranki_model::Store;
use ranki_storage::Collection;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;

use crate::CliError;
use crate::CliResult;
use crate::cli::Cli;
use crate::cli::Command;
use crate::commands::cards::print_card;
use crate::commands::cards::print_due;
use crate::commands::decks::list_decks;
use crate::commands::decks::run_deck_command;
#[cfg(feature = "desktop")]
use crate::commands::gui::open_gui;
use crate::commands::models::print_models;
use crate::commands::notes::add_note;
use crate::commands::notes::print_note_edit;
use crate::commands::occlusion::add_image_occlusion;
use crate::commands::package::export_colpkg_package;
use crate::commands::package::export_package;
use crate::commands::package::import_package;
use crate::commands::package::is_colpkg;
use crate::commands::package::restore_package;
use crate::commands::review::print_answer;
use crate::commands::search::print_search;
use crate::commands::stats::print_stats;
use crate::config;
use crate::connect;
use crate::mcp;
use crate::optimize;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::now_secs;
use crate::store::open_or_create;
use crate::sync;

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

#[expect(
    clippy::struct_excessive_bools,
    reason = "startup and shutdown flags are independent inputs"
)]
struct SyncRun {
    settings: config::Settings,
    final_settings: config::Settings,
    auth: Option<sync::SyncAuth>,
    startup_sync: Option<SyncOutcome>,
    startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    shutdown_allowed: bool,
    #[cfg(feature = "desktop")]
    defer_startup_sync: bool,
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

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "dispatch maps each subcommand once and takes injected seams"
)]
#[cfg_attr(
    feature = "desktop",
    expect(
        clippy::excessive_nesting,
        reason = "GUI dispatch adds one more nested branch"
    )
)]
#[cfg_attr(
    not(feature = "desktop"),
    expect(
        clippy::needless_pass_by_ref_mut,
        reason = "only the GUI branch updates the final settings"
    )
)]
fn dispatch_command(
    command: Command,
    run: &mut SyncRun,
    config: &mut config::Config,
    transport: &mut dyn SyncTransport,
    json: bool,
) -> CliResult<()> {
    let scheduler = ranki_core::from_settings(&run.settings);
    let collection_path = run.settings.paths.collection.as_path();
    let media_dir = run.settings.paths.media_dir.as_path();
    match command {
        Command::Mcp => {
            mcp::serve(&run.settings.paths, scheduler, run.settings.math_syntax)
        }
        #[cfg(feature = "desktop")]
        Command::Gui { rune_args } => {
            // Rune reads its flags from the process argv; clap only absorbs them.
            drop(rune_args);
            match open_gui(
                &run.settings,
                config,
                run.defer_startup_sync,
                &run.startup_sync_result,
            ) {
                Ok(ui_settings) => {
                    if let Some(settings_from_ui) = ui_settings {
                        run.final_settings = settings_from_ui;
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            }
        }
        Command::Import {
            package,
            update_notes,
            update_notetypes,
            merge_notetypes,
            no_scheduling,
            no_deck_configs,
        } => {
            let result = if is_colpkg(&package) {
                restore_package(
                    collection_path,
                    media_dir,
                    &run.settings.paths.sync_state,
                    &package,
                )
            } else {
                let options = ranki_format::ImportOptions {
                    update_notes,
                    update_notetypes,
                    merge_notetypes,
                    with_scheduling: !no_scheduling,
                    with_deck_configs: !no_deck_configs,
                };
                import_package(collection_path, media_dir, &package, options)
            };
            if result.is_ok() {
                maybe_optimize(config, &run.settings);
            }
            result
        }
        Command::Export {
            package,
            legacy,
            no_scheduling,
            no_deck_configs,
            no_media,
            force,
        } => export_package(
            collection_path,
            media_dir,
            &package,
            ExportOptions {
                legacy,
                with_scheduling: !no_scheduling,
                with_deck_configs: !no_deck_configs,
                with_media: !no_media,
                overwrite: force,
            },
        ),
        Command::ExportColpkg {
            package,
            legacy,
            no_scheduling,
            no_deck_configs,
            no_media,
            force,
        } => export_colpkg_package(
            collection_path,
            media_dir,
            &package,
            ExportOptions {
                legacy,
                with_scheduling: !no_scheduling,
                with_deck_configs: !no_deck_configs,
                with_media: !no_media,
                overwrite: force,
            },
        ),
        Command::Check => check(collection_path, json),
        Command::Connect { port } => {
            let collection = open_or_create(collection_path)?;
            drop(collection);
            connect::serve(
                collection_path,
                port,
                media_dir,
                &scheduler,
                run.settings.math_syntax,
            )
        }
        Command::Sync {
            status,
            full_upload,
            full_download,
            ..
        } => {
            let mode = if status {
                sync::SyncMode::Status
            } else if full_upload {
                sync::SyncMode::FullUpload
            } else if full_download {
                sync::SyncMode::FullDownload
            } else {
                sync::SyncMode::Safe
            };
            let result = sync::manual_sync(
                sync::TransportRef(transport),
                &run.settings,
                run.auth.as_ref(),
                mode,
            );
            if result.is_ok() && mode != sync::SyncMode::Status {
                maybe_optimize(config, &run.settings);
            }
            let report = result
                .map_err(|error| CliError::Message(format!("sync: {error}")))?;
            if json
                && mode == sync::SyncMode::Status
                && let Some(value) = report.json.as_ref()
            {
                write_json(value)
            } else {
                write_line(format_args!("{report}"))
            }
        }
        Command::Decks
        | Command::DeckCreate { .. }
        | Command::DeckRename { .. }
        | Command::DeckRemove { .. }
        | Command::Due { .. }
        | Command::Search { .. }
        | Command::Show { .. }
        | Command::AddNote { .. }
        | Command::NoteEdit { .. }
        | Command::AddImageOcclusion { .. }
        | Command::Models
        | Command::Answer { .. }
        | Command::Stats { .. } => {
            let mut collection = open_or_create(collection_path)?;
            run_store_command(
                &mut collection,
                command,
                &scheduler,
                media_dir,
                run.settings.math_syntax,
                json,
            )
        }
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

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "store dispatch takes injected test seams"
)]
pub fn run_store_command(
    collection: &mut Collection,
    command: Command,
    scheduler: &FsrsScheduler,
    media_dir: &Path,
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    match command {
        Command::Decks => list_decks(collection, json),
        Command::DeckCreate { .. }
        | Command::DeckRename { .. }
        | Command::DeckRemove { .. } => run_deck_command(collection, command),
        Command::Due { deck, limit, long } => {
            print_due(collection, deck.as_ref(), limit, long, json)
        }
        Command::Search {
            query,
            limit,
            offset,
            long,
        } => print_search(collection, &query, limit, offset, long, json),
        Command::Show { card_id } => print_card(collection, card_id, json),
        Command::AddNote {
            model,
            deck,
            fields,
            tags,
        } => {
            add_note(collection, &model, &deck, fields, tags, math_syntax, json)
        }
        Command::NoteEdit {
            note_id,
            fields,
            tags,
            clear_tags,
            deck,
            expected_modified,
        } => print_note_edit(
            collection,
            note_id,
            &fields,
            tags,
            clear_tags,
            deck.as_ref(),
            expected_modified,
            math_syntax,
            json,
        ),
        Command::AddImageOcclusion {
            deck,
            image,
            occlusions,
            rects,
            ellipses,
            header,
            back_extra,
            comments,
            tags,
        } => add_image_occlusion(
            collection,
            media_dir,
            &deck,
            &image,
            &occlusions,
            &rects,
            &ellipses,
            header.as_deref(),
            back_extra.as_deref(),
            comments.as_deref(),
            &tags,
            math_syntax,
            json,
        ),
        Command::Models => print_models(collection, json),
        Command::Answer { card_id, rating } => {
            print_answer(collection, card_id, rating, scheduler, json)
        }
        Command::Stats { deck } => print_stats(collection, deck.as_ref(), json),
        #[cfg(feature = "desktop")]
        Command::Gui { .. } => Ok(()),
        Command::Import { .. }
        | Command::Export { .. }
        | Command::ExportColpkg { .. }
        | Command::Check
        | Command::Connect { .. }
        | Command::Sync { .. }
        | Command::Mcp => Ok(()),
    }
}

fn check(path: &Path, json: bool) -> CliResult<()> {
    let collection = open_or_create(path)?;
    collection.decks()?;
    collection.models()?;
    collection.stats(None, now_secs()?)?;
    collection.collection_modified()?;
    collection.checkpoint()?;
    collection.close()?;
    if json {
        return write_json(&json!({"ok": true}));
    }
    write_line(format_args!("ok"))
}
