//! Routing of a parsed subcommand to the handler that runs it.

use ranki_core::FsrsScheduler;
use ranki_format::ExportOptions;
use ranki_format::shared::record_link;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use ranki_sync::SyncTransport;
use std::path::Path;

use crate::CliError;
use crate::CliResult;
use crate::cli::Command;
use crate::commands::cards::delete_card;
use crate::commands::cards::forget_card;
use crate::commands::cards::move_card;
use crate::commands::cards::print_card;
use crate::commands::cards::print_due;
use crate::commands::cards::reschedule_card;
use crate::commands::cards::set_due_date;
use crate::commands::cards::suspend_card;
use crate::commands::cards::unsuspend_card;
use crate::commands::check::check;
use crate::commands::check::media_purge;
use crate::commands::decks::DeckCommand;
use crate::commands::decks::list_decks;
use crate::commands::decks::run_deck_command;
use crate::commands::decks::run_filter_command;
#[cfg(feature = "desktop")]
use crate::commands::gui::open_gui;
use crate::commands::limits::deck_limits;
use crate::commands::limits::rollover;
use crate::commands::models::print_models;
use crate::commands::notes::add_note;
use crate::commands::notes::delete_note;
use crate::commands::notes::print_note_edit;
use crate::commands::occlusion::add_image_occlusion;
use crate::commands::package::export_csv_package;
use crate::commands::package::export_with_checkpoint;
use crate::commands::package::import_package;
use crate::commands::package::restore_package;
use crate::commands::review::print_answer;
use crate::commands::search::print_search;
use crate::commands::shared::SharedAction;
use crate::commands::shared::run_shared;
use crate::commands::stats::print_stats;
use crate::config;
use crate::connect;
use crate::mcp;
use crate::output::write_json;
use crate::output::write_line;
use crate::run::SyncRun;
use crate::run::maybe_optimize;
use crate::store::open_existing;
use crate::store::open_existing_read_only;
use crate::store::open_or_create;
use crate::sync;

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
pub fn dispatch_command(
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
        Command::SyncAfterQuit => {
            // Nothing reads this result: the window it belongs to is gone.
            let _ = sync::sync_once(
                sync::TransportRef(transport),
                &run.settings,
                run.auth.as_ref(),
            );
            Ok(())
        }
        Command::Mcp => {
            mcp::serve(&run.settings.paths, scheduler, run.settings.math_syntax)
        }
        Command::Completions { .. } => Ok(()),
        #[cfg(feature = "desktop")]
        Command::Gui { rune_args } => {
            // Rune reads its flags from the process argv; clap only absorbs them.
            drop(rune_args);
            match open_gui(
                &run.settings,
                config,
                run.defer_startup_sync,
                &run.startup_sync_result,
                run.shared_update.as_deref(),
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
            no_media,
            ..
        } => {
            if run.restore_command && no_media {
                return Err(CliError::Message(String::from(
                    "import: --no-media does not apply to a colpkg restore",
                )));
            }
            let options = ranki_format::ImportOptions {
                update_notes,
                update_notetypes,
                merge_notetypes,
                with_scheduling: !no_scheduling,
                with_deck_configs: !no_deck_configs,
                with_media: !no_media,
            };
            let staged = run.import_snapshot.as_ref().map_or_else(
                || package.clone(),
                |snapshot| snapshot.path().to_path_buf(),
            );
            let result = if run.restore_command {
                restore_package(
                    collection_path,
                    media_dir,
                    &run.settings.paths.sync_state,
                    &staged,
                    json,
                )
            } else {
                import_package(
                    collection_path,
                    media_dir,
                    &staged,
                    options,
                    json,
                )
            };
            if result.is_ok() {
                if !run.restore_command
                    && let Some(state) = run.import_state
                    && let Err(error) =
                        record_link(collection_path, &package, state)
                {
                    eprintln!("ranki: shared: {error}");
                }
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
        } => export_with_checkpoint(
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
            ranki_format::export_apkg_with_options,
        ),
        Command::ExportColpkg {
            package,
            legacy,
            no_scheduling,
            no_deck_configs,
            no_media,
            force,
        } => export_with_checkpoint(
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
            ranki_format::export_colpkg_with_options,
        ),
        Command::ExportCsv { package, force } => {
            export_csv_package(collection_path, media_dir, &package, force)
        }
        Command::Check { fix, media } => {
            check(collection_path, media_dir, json, fix, media)
        }
        Command::MediaPurge { yes } => {
            media_purge(collection_path, media_dir, yes, json)
        }
        Command::Connect { port } => {
            let collection = open_or_create(collection_path)?;
            let server = connect::bind(port)?;
            connect::serve(
                &server,
                collection,
                media_dir,
                &scheduler,
                run.settings.math_syntax,
            )
        }
        Command::Shared { update, forget } => {
            let action = if forget {
                SharedAction::Forget
            } else if update {
                SharedAction::Update
            } else {
                SharedAction::List
            };
            run_shared(&run.settings, action, json)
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
        | Command::Rollover { set: None } => with_open_collection(
            &OpenMode::ReadOnly,
            collection_path,
            command,
            run,
            &scheduler,
            media_dir,
        ),
        Command::DeckCreate { .. }
        | Command::DeckRename { .. }
        | Command::DeckRemove { .. }
        | Command::DeckFilter { .. }
        | Command::AddNote { .. }
        | Command::NoteEdit { .. }
        | Command::AddImageOcclusion { .. } => with_open_collection(
            &OpenMode::Create,
            collection_path,
            command,
            run,
            &scheduler,
            media_dir,
        ),
        Command::CardSuspend { .. }
        | Command::CardUnsuspend { .. }
        | Command::CardMove { .. }
        | Command::CardForget { .. }
        | Command::CardReschedule { .. }
        | Command::CardSetDueDate { .. }
        | Command::CardDelete { .. }
        | Command::NoteDelete { .. }
        | Command::Answer { .. }
        | Command::DeckLimits { .. }
        | Command::Rollover { .. } => with_open_collection(
            &OpenMode::Existing,
            collection_path,
            command,
            run,
            &scheduler,
            media_dir,
        ),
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
        Command::DeckCreate { name } => {
            run_deck_command(collection, DeckCommand::Create { name })
        }
        Command::DeckRename { deck, name } => {
            run_deck_command(collection, DeckCommand::Rename { deck, name })
        }
        Command::DeckRemove { deck, force } => {
            run_deck_command(collection, DeckCommand::Remove { deck, force })
        }
        Command::DeckFilter { .. } => {
            run_filter_command(collection, command, json)
        }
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
        Command::CardSuspend { card_id } => {
            suspend_card(collection, card_id, json)
        }
        Command::CardUnsuspend { card_id } => {
            unsuspend_card(collection, card_id, json)
        }
        Command::CardMove { card_id, deck } => {
            move_card(collection, card_id, &deck, json)
        }
        Command::CardForget {
            card_id,
            reset_counts,
        } => forget_card(collection, card_id, reset_counts, json),
        Command::CardReschedule { card_id, interval } => {
            reschedule_card(collection, card_id, interval, json)
        }
        Command::CardSetDueDate { card_id, date } => {
            set_due_date(collection, card_id, &date, json)
        }
        Command::CardDelete { card_id } => {
            delete_card(collection, card_id, media_dir, json)
        }
        Command::NoteDelete { note_id } => {
            delete_note(collection, note_id, media_dir, json)
        }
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
        Command::DeckLimits { deck, new, reviews } => {
            deck_limits(collection, &deck, new, reviews, json)
        }
        Command::Rollover { set } => rollover(collection, set, json),
        Command::Answer { card_id, rating } => {
            print_answer(collection, card_id, rating, scheduler, json)
        }
        Command::Stats { deck } => print_stats(collection, deck.as_ref(), json),
        #[cfg(feature = "desktop")]
        Command::Gui { .. } => Ok(()),
        Command::SyncAfterQuit
        | Command::Import { .. }
        | Command::Export { .. }
        | Command::ExportColpkg { .. }
        | Command::ExportCsv { .. }
        | Command::Check { .. }
        | Command::MediaPurge { .. }
        | Command::Connect { .. }
        | Command::Sync { .. }
        | Command::Shared { .. }
        | Command::Mcp
        | Command::Completions { .. } => Ok(()),
    }
}

enum OpenMode {
    ReadOnly,
    Create,
    Existing,
}

#[expect(
    clippy::too_many_arguments,
    reason = "opening helper shares the dispatch inputs"
)]
fn with_open_collection(
    mode: &OpenMode,
    path: &Path,
    command: Command,
    run: &SyncRun,
    scheduler: &FsrsScheduler,
    media_dir: &Path,
) -> CliResult<()> {
    let mut collection = match mode {
        OpenMode::ReadOnly => open_existing_read_only(path)?,
        OpenMode::Create => open_or_create(path)?,
        OpenMode::Existing => open_existing(path)?,
    };
    run_store_command(
        &mut collection,
        command,
        scheduler,
        media_dir,
        run.settings.math_syntax,
        run.json,
    )
}
#[cfg(test)]
mod tests {

    use ranki_model::Store as _;
    use ranki_storage::Collection;

    use std::path::Path;

    use super::run_store_command;

    use crate::test_cli::parse;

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
}
