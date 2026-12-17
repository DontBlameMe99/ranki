use ranki_format::shared::PackageState;
use ranki_format::shared::record_link;
use ranki_model::Store;
use ranki_sync::SyncTransport;
use std::path::Path;
use std::path::PathBuf;

use crate::CliError;
use crate::CliResult;
use crate::cli::Command;
use crate::commands::StoreContext;
use crate::commands::cards;
use crate::commands::check;
use crate::commands::decks;
#[cfg(feature = "desktop")]
use crate::commands::gui;
use crate::commands::limits;
use crate::commands::models;
use crate::commands::notes;
use crate::commands::package::CsvExportArgs;
use crate::commands::package::ExportJob;
use crate::commands::package::ExportKind;
use crate::commands::package::ImportArgs;
use crate::commands::package::ImportJob;
use crate::commands::package::ImportPlan;
use crate::commands::package::PackageExportArgs;
use crate::commands::package::RestoreJob;
use crate::commands::shared::SharedAction;
use crate::commands::shared::run_shared;
use crate::commands::stats;
use crate::config;
use crate::connect;
use crate::mcp;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;
use crate::run::SyncRun;
use crate::run::maybe_optimize;
use crate::store::now_secs;
use crate::store::open_existing;
use crate::store::open_existing_read_only;
use crate::store::open_or_create;
use crate::sync;

pub struct CommandSession<'a> {
    pub run: &'a mut SyncRun,
    pub config: &'a mut config::Config,
    pub transport: &'a mut dyn SyncTransport,
}

impl CommandSession<'_> {
    pub fn execute(&mut self, command: Command) -> CliResult<()> {
        match command {
            Command::SyncAfterQuit => {
                self.run_sync_after_quit();
                Ok(())
            }
            Command::Mcp => self.run_mcp(),
            Command::Completions { .. } => Ok(()),
            #[cfg(feature = "desktop")]
            Command::Gui { .. } => self.run_gui(),
            Command::Import(args) => self.run_import(&args),
            Command::Export(args) => {
                self.run_package_export(ExportKind::Apkg, &args)
            }
            Command::ExportColpkg(args) => {
                self.run_package_export(ExportKind::Colpkg, &args)
            }
            Command::ExportCsv(args) => self.run_csv_export(&args),
            command @ Command::Check { .. } => self.run_check(&command),
            Command::MediaPurge { yes } => self.run_purge(yes),
            Command::Connect { port } => self.run_connect(port),
            command @ Command::Shared { .. } => self.run_shared(&command),
            command @ Command::Sync { .. } => self.run_sync_command(&command),
            Command::Decks
            | Command::Due(_)
            | Command::Search(_)
            | Command::Show { .. }
            | Command::Models
            | Command::Stats { .. }
            | Command::DeckLimits(limits::DeckLimitsArgs {
                new: None,
                reviews: None,
                ..
            })
            | Command::Rollover(limits::RolloverArgs { set: None }) => {
                self.run_store(OpenMode::ReadOnly, command)
            }
            Command::DeckCreate(_)
            | Command::DeckRename(_)
            | Command::DeckRemove(_)
            | Command::DeckFilter { .. }
            | Command::AddNote(_)
            | Command::NoteEdit(_)
            | Command::AddImageOcclusion(_) => {
                self.run_store(OpenMode::Create, command)
            }
            Command::CardSuspend { .. }
            | Command::CardUnsuspend { .. }
            | Command::CardMove { .. }
            | Command::CardForget { .. }
            | Command::CardReschedule { .. }
            | Command::CardSetDueDate { .. }
            | Command::CardDelete { .. }
            | Command::NoteDelete { .. }
            | Command::Answer(_)
            | Command::DeckLimits(_)
            | Command::Rollover(_) => {
                self.run_store(OpenMode::Existing, command)
            }
        }
    }

    fn run_store(&self, mode: OpenMode, command: Command) -> CliResult<()> {
        let scheduler = ranki_core::from_settings(&self.run.settings);
        let collection_path = self.run.settings.paths.collection.as_path();
        let mut collection = match mode {
            OpenMode::ReadOnly => open_existing_read_only(collection_path)?,
            OpenMode::Create => open_or_create(collection_path)?,
            OpenMode::Existing => open_existing(collection_path)?,
        };
        let mut ctx = StoreContext {
            collection: &mut collection,
            media_dir: self.run.settings.paths.media_dir.as_path(),
            scheduler: &scheduler,
            math_syntax: self.run.settings.math_syntax,
            output: self.run.output,
        };
        run_store_command(command, &mut ctx)
    }

    fn run_sync_after_quit(&mut self) {
        let _ = sync::sync_once(
            sync::TransportRef(self.transport),
            &self.run.settings,
            self.run.auth.as_ref(),
        );
    }

    fn run_mcp(&self) -> CliResult<()> {
        let scheduler = ranki_core::from_settings(&self.run.settings);
        mcp::serve(&self.run.settings, scheduler)
    }

    #[cfg(feature = "desktop")]
    fn run_gui(&mut self) -> CliResult<()> {
        if let Some(settings) = gui::open(self.run, self.config)? {
            self.run.final_settings = settings;
        }
        Ok(())
    }

    fn run_import(&mut self, args: &ImportArgs) -> CliResult<()> {
        let restore = self.run.is_restore();
        if restore && args.skips_media() {
            return Err(CliError::Message(String::from(
                "import: --no-media does not apply to a colpkg restore",
            )));
        }
        let package = self.run.import_plan.as_ref().map_or_else(
            || args.package.clone(),
            |plan| plan.path().to_path_buf(),
        );
        let link = match &self.run.import_plan {
            Some(ImportPlan::Merge {
                source,
                state: Some(state),
                ..
            }) if !restore => Some((source.clone(), *state)),
            _ => None,
        };
        let collection_path = self.run.settings.paths.collection.as_path();
        let media_dir = self.run.settings.paths.media_dir.as_path();
        let result = if restore {
            RestoreJob {
                collection: collection_path,
                media_dir,
                sync_state: self.run.settings.paths.sync_state.as_path(),
                package: &package,
                output: self.run.output,
            }
            .run()
        } else {
            ImportJob {
                collection: collection_path,
                media_dir,
                package: &package,
                options: args.options(),
                output: self.run.output,
            }
            .run()
        };
        if result.is_ok() {
            record_import_link(link, collection_path);
            maybe_optimize(self.config, &self.run.settings);
        }
        result
    }

    fn run_package_export(
        &self,
        kind: ExportKind,
        args: &PackageExportArgs,
    ) -> CliResult<()> {
        let options = args.options();
        ExportJob {
            collection: &self.run.settings.paths.collection,
            media_dir: &self.run.settings.paths.media_dir,
            package: &args.package,
            kind,
            options,
        }
        .run()
    }

    fn run_csv_export(&self, args: &CsvExportArgs) -> CliResult<()> {
        let options = args.options();
        ExportJob {
            collection: &self.run.settings.paths.collection,
            media_dir: &self.run.settings.paths.media_dir,
            package: &args.package,
            kind: ExportKind::Csv,
            options,
        }
        .run()
    }

    fn run_check(&self, command: &Command) -> CliResult<()> {
        let Command::Check { fix, media } = command else {
            return Ok(());
        };
        let fix = *fix;
        let media = *media;
        let path = self.run.settings.paths.collection.as_path();
        let media_dir = self.run.settings.paths.media_dir.as_path();
        let mut collection = open_or_create(path)?;
        let fixed = fix.then(|| collection.fix_database()).transpose()?;
        let report = collection.check_database()?;
        collection.decks()?;
        collection.models()?;
        collection.stats(None, now_secs()?)?;
        collection.collection_modified()?;
        collection.checkpoint()?;
        let found = media
            .then(|| ranki_format::check_media(path, media_dir))
            .transpose()?;
        let outcome = check::CheckOutcome::new(report, found, fixed);
        collection.close()?;
        outcome.finish(self.run.output)
    }

    fn run_purge(&self, yes: bool) -> CliResult<()> {
        let path = self.run.settings.paths.collection.as_path();
        let media_dir = self.run.settings.paths.media_dir.as_path();
        let collection = open_or_create(path)?;
        collection.close()?;
        if yes {
            check::purge_unused_media(path, media_dir, self.run.output)
        } else {
            check::list_unused_media(path, media_dir, self.run.output)
        }
    }

    fn run_connect(&self, port: u16) -> CliResult<()> {
        // Bind first: the listen backlog completes handshakes
        // before the collection opens, and a taken port fails
        // before any collection file is created.
        let server = connect::bind(port)?;
        let collection = open_or_create(&self.run.settings.paths.collection)?;
        let scheduler = ranki_core::from_settings(&self.run.settings);
        connect::Api::new(collection, &self.run.settings, scheduler)
            .serve(&server)
    }

    fn run_shared(&self, command: &Command) -> CliResult<()> {
        let Command::Shared { update, forget } = command else {
            return Ok(());
        };
        let action = if *forget {
            SharedAction::Forget
        } else if *update {
            SharedAction::Update
        } else {
            SharedAction::List
        };
        run_shared(&self.run.settings, action, self.run.output)
    }

    fn run_sync_command(&mut self, command: &Command) -> CliResult<()> {
        let Command::Sync {
            status,
            full_upload,
            full_download,
            ..
        } = command
        else {
            return Ok(());
        };
        let mode = if *status {
            sync::SyncMode::Status
        } else if *full_upload {
            sync::SyncMode::FullUpload
        } else if *full_download {
            sync::SyncMode::FullDownload
        } else {
            sync::SyncMode::Safe
        };
        let result = sync::ManualSync {
            settings: &self.run.settings,
            auth: self.run.auth.as_ref(),
            mode,
        }
        .run(sync::TransportRef(self.transport));
        if result.is_ok() && mode != sync::SyncMode::Status {
            maybe_optimize(self.config, &self.run.settings);
        }
        let report = result
            .map_err(|error| CliError::Message(format!("sync: {error}")))?;
        if matches!(self.run.output, OutputFormat::Json)
            && mode == sync::SyncMode::Status
            && let Some(value) = report.json.as_ref()
        {
            write_json(value)
        } else {
            write_line(format_args!("{report}"))
        }
    }
}

pub fn dispatch_command(
    command: Command,
    session: &mut CommandSession<'_>,
) -> CliResult<()> {
    session.execute(command)
}

fn record_import_link(
    link: Option<(PathBuf, PackageState)>,
    collection: &Path,
) {
    if let Some((source, state)) = link
        && let Err(error) = record_link(collection, &source, state)
    {
        eprintln!("ranki: shared: {error}");
    }
}

pub fn run_store_command(
    command: Command,
    ctx: &mut StoreContext<'_>,
) -> CliResult<()> {
    match command {
        Command::Decks => decks::list_decks(ctx),
        Command::DeckCreate(args) => args.run(ctx),
        Command::DeckRename(args) => args.run(ctx),
        Command::DeckRemove(args) => args.run(ctx),
        Command::DeckFilter { command } => command.run(ctx),
        Command::Due(args) => args.run(ctx),
        Command::Search(args) => args.run(ctx),
        Command::Show { card_id } => cards::print_card(ctx, card_id),
        Command::CardSuspend { card_id } => cards::suspend_card(ctx, card_id),
        Command::CardUnsuspend { card_id } => {
            cards::unsuspend_card(ctx, card_id)
        }
        Command::CardMove { card_id, deck } => {
            cards::move_card(ctx, card_id, &deck)
        }
        Command::CardForget {
            card_id,
            reset_counts,
        } => cards::forget_card(ctx, card_id, reset_counts),
        Command::CardReschedule { card_id, interval } => {
            cards::reschedule_card(ctx, card_id, interval)
        }
        Command::CardSetDueDate { card_id, date } => {
            cards::set_due_date(ctx, card_id, &date)
        }
        Command::CardDelete { card_id } => cards::delete_card(ctx, card_id),
        Command::NoteDelete { note_id } => notes::delete_note(ctx, note_id),
        Command::AddNote(args) => args.run(ctx),
        Command::NoteEdit(args) => args.run(ctx),
        Command::AddImageOcclusion(args) => args.run(ctx),
        Command::Models => models::print_models(ctx),
        Command::DeckLimits(args) => args.run(ctx),
        Command::Rollover(args) => args.run(ctx),
        Command::Answer(args) => args.run(ctx),
        Command::Stats { deck } => stats::print_stats(ctx, deck.as_ref()),
        #[cfg(feature = "desktop")]
        Command::Gui { .. } => Ok(()),
        Command::SyncAfterQuit
        | Command::Import(_)
        | Command::Export(_)
        | Command::ExportColpkg(_)
        | Command::ExportCsv(_)
        | Command::Check { .. }
        | Command::MediaPurge { .. }
        | Command::Connect { .. }
        | Command::Sync { .. }
        | Command::Shared { .. }
        | Command::Mcp
        | Command::Completions { .. } => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenMode {
    ReadOnly,
    Create,
    Existing,
}
