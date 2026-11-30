#![cfg(not(any(target_os = "android", target_os = "ios")))]

//! Command line entry point for Ranki.

mod config;
mod connect;
mod error;
mod mcp;
mod optimize;
mod sync;

use clap::CommandFactory;
use clap::Parser;
use clap::Subcommand;
use clap_complete::CompleteEnv;
use clap_complete::aot::Shell;
use clap_complete::aot::generate;
use ranki_core::FsrsScheduler;
use ranki_format::ExportOptions;
use ranki_format::PackageKind;
use ranki_format::UpdateCondition;
use ranki_format::detect_package_kind;
use ranki_format::export_apkg_with_options;
use ranki_format::export_colpkg_with_options;
use ranki_format::restore_colpkg;
use ranki_math::FieldError;
use ranki_model::CardQueue;
use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_model::NewNote;
use ranki_model::Rating;
use ranki_model::ReviewDecision;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_model::occlusion::{
    MaskShape, NormalizedRect, OcclusionMask, occlusion_field,
};
use ranki_model::parse_image_occlusion_field;
use ranki_storage::Collection;
#[cfg(feature = "desktop")]
use ranki_storage::ReopeningCollection;
use ranki_sync::SyncError;
use ranki_sync::SyncOutcome;
use ranki_sync::SyncTransport;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fmt::Display;
use std::fs;
use std::fs::OpenOptions;
use std::io;
use std::io::IsTerminal;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::process::ExitCode;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::Mutex;
#[cfg(feature = "desktop")]
use std::thread;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use thiserror::Error;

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

#[derive(Clone, Debug, PartialEq, Eq)]
enum ModelRef {
    Id(Id),
    Name(String),
}

impl FromStr for ModelRef {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.trim().is_empty() {
            return Err("model cannot be empty".to_owned());
        }
        Ok(value
            .parse::<Id>()
            .map_or_else(|_| Self::Name(value.to_owned()), Self::Id))
    }
}

impl PartialEq<i64> for ModelRef {
    fn eq(&self, other: &i64) -> bool {
        matches!(self, Self::Id(id) if id == other)
    }
}

impl Display for ModelRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(formatter, "{id}"),
            Self::Name(name) => write!(formatter, "{name}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DeckRef {
    Id(Id, String),
    Name(String),
}

impl DeckRef {
    fn original(&self) -> &str {
        match self {
            Self::Id(_, original) | Self::Name(original) => original,
        }
    }
}

impl FromStr for DeckRef {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.trim().is_empty() {
            return Err("deck cannot be empty".to_owned());
        }
        Ok(value.parse::<Id>().map_or_else(
            |_| Self::Name(value.to_owned()),
            |id| Self::Id(id, value.to_owned()),
        ))
    }
}

impl Display for DeckRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.original())
    }
}
#[derive(Debug, Parser)]
#[command(
    name = "ranki",
    version,
    propagate_version = true,
    about = "Anki-compatible flashcard app"
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mutually exclusive sync flags map directly onto CLI switches"
)]
struct Cli {
    /// Use this directory for the collection and sync state instead of the
    /// environment or desktop defaults.
    #[arg(
        long,
        global = true,
        value_name = "DIR",
        help_heading = "Global options"
    )]
    data_dir: Option<PathBuf>,
    /// The benchmark harness is shared with older commits that require this
    /// flag, so it parses here. It must name the collection inside the data
    /// directory and never selects storage.
    #[arg(
        long = "collection",
        global = true,
        hide = true,
        value_name = "PATH",
        help_heading = "Global options"
    )]
    bench_collection: Option<PathBuf>,
    /// Print machine-readable JSON Lines instead of text output.
    #[arg(long, global = true, help_heading = "Output options")]
    json: bool,
    /// Turn syncing with `AnkiWeb` on for this command.
    #[arg(
        long,
        global = true,
        conflicts_with = "no_sync",
        help_heading = "Sync options"
    )]
    sync: bool,
    /// Turn syncing with `AnkiWeb` off for this command.
    #[arg(
        long,
        global = true,
        conflicts_with = "sync",
        help_heading = "Sync options"
    )]
    no_sync: bool,
    /// Sync at startup and shutdown when sync is enabled.
    #[arg(
        long,
        global = true,
        conflicts_with = "no_sync_auto",
        help_heading = "Sync options"
    )]
    sync_auto: bool,
    /// Skip the automatic startup and shutdown sync.
    #[arg(
        long,
        global = true,
        conflicts_with = "sync_auto",
        help_heading = "Sync options"
    )]
    no_sync_auto: bool,
    /// Use this `AnkiWeb` username instead of the configured one.
    #[arg(
        long,
        global = true,
        value_name = "USER",
        help_heading = "Sync options"
    )]
    sync_username: Option<String>,
    /// Read the `AnkiWeb` host key from this file.
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help_heading = "Sync options"
    )]
    sync_hkey_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    #[cfg(feature = "desktop")]
    /// Open the review window.
    Gui {
        /// Flags after `--` belong to Rune. Rune reads them from the process
        /// command line; clap only has to accept them here.
        #[arg(last = true, allow_hyphen_values = true)]
        rune_args: Vec<String>,
    },
    /// List decks in the collection.
    Decks,
    /// Create a deck.
    DeckCreate {
        /// Deck name; use `::` for subdecks.
        name: String,
    },
    /// Rename a deck and its subdecks.
    DeckRename {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
        name: String,
    },
    /// Remove a deck and its subdecks.
    DeckRemove {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
        /// Remove decks that contain cards.
        #[arg(long)]
        force: bool,
    },
    /// Show cards that are due.
    Due {
        /// Deck id or name; omit to show all decks.
        #[arg(long, value_name = "ID_OR_NAME")]
        deck: Option<DeckRef>,
        /// Maximum number of cards to show (default: 20).
        #[arg(long, value_name = "N", value_parser = parse_limit)]
        limit: Option<usize>,
        /// Include each card's note fields.
        #[arg(long)]
        long: bool,
    },
    /// Find cards with an Anki-style query.
    Search {
        /// Supports `deck:`, `tag:`, `note:`, `is:`, quoted text, and `*`.
        ///
        /// Prints one card id per line in search order. Use `--limit` and
        /// `--offset` to page through results, and `--long` to include fields.
        #[arg(allow_hyphen_values = true)]
        query: String,
        /// Maximum number of cards to return when paging.
        #[arg(long, value_name = "N", value_parser = parse_limit)]
        limit: Option<usize>,
        /// Number of matching cards to skip.
        #[arg(long, value_name = "N")]
        offset: Option<usize>,
        /// Include each card's note fields.
        #[arg(long)]
        long: bool,
    },
    /// Inspect a card, its note, and its field values.
    Show {
        /// Card id to inspect.
        card_id: Id,
    },
    /// Inspect a card's stored state without writing to the collection.
    CardInfo {
        /// Card id to inspect.
        card_id: Id,
    },
    /// Suspend a card so it is not due.
    CardSuspend {
        /// Card id to suspend.
        card_id: Id,
    },
    /// Restore a suspended card to its normal queue.
    CardUnsuspend {
        /// Card id to unsuspend.
        card_id: Id,
    },
    /// Move a card to another deck.
    CardMove {
        /// Card id to move.
        card_id: Id,
        /// Deck id or name for the card.
        #[arg(long, value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
    /// Delete one card and its note when no cards remain.
    CardDelete {
        /// Card id to delete.
        card_id: Id,
    },
    /// Delete a note and all of its cards.
    NoteDelete {
        /// Note id to delete.
        note_id: Id,
    },
    /// Add a note and its cards.
    AddNote {
        /// Note model id or name.
        #[arg(
            long = "model",
            visible_alias = "model-id",
            value_name = "ID_OR_NAME"
        )]
        model: ModelRef,
        /// Deck id or name for the new cards.
        #[arg(
            long = "deck",
            visible_alias = "deck-id",
            value_name = "ID_OR_NAME"
        )]
        deck: DeckRef,
        /// Note fields in the model's field order; repeat once per field.
        #[arg(long = "field", value_name = "TEXT", allow_hyphen_values = true)]
        fields: Vec<String>,
        /// Tag to add; repeat once per tag.
        #[arg(long = "tag", value_name = "TAG", allow_hyphen_values = true)]
        tags: Vec<String>,
    },

    /// Edit a note's fields, tags, and deck in place.
    #[command(group(
        clap::ArgGroup::new("note_edit")
            .required(true)
            .multiple(true)
            .args(["fields", "tags", "clear_tags", "deck"])
    ))]
    NoteEdit {
        /// Note id to edit.
        note_id: Id,
        /// Note fields in the model's field order; repeat once per field.
        #[arg(long = "field", value_name = "TEXT", allow_hyphen_values = true)]
        fields: Vec<String>,
        /// Replace all tags; repeat once per tag.
        #[arg(
            long = "tag",
            value_name = "TAG",
            conflicts_with = "clear_tags",
            allow_hyphen_values = true
        )]
        tags: Vec<String>,
        /// Remove all tags.
        #[arg(long)]
        clear_tags: bool,
        /// Move the note's cards to this deck.
        #[arg(long, visible_alias = "deck-id", value_name = "ID_OR_NAME")]
        deck: Option<DeckRef>,
        /// Reject the edit if the note changed since this modification time.
        #[arg(long, value_name = "SECONDS")]
        expected_modified: Option<i64>,
    },
    /// Add a built-in Image Occlusion note from an image and cloze markers.
    AddImageOcclusion {
        #[arg(long = "deck", value_name = "ID_OR_NAME")]
        deck: DeckRef,
        /// Image file to read.
        #[arg(long, value_name = "PATH")]
        image: PathBuf,
        #[arg(
            long = "occlusion",
            value_name = "MARKER",
            required_unless_present_any = ["rects", "ellipses"],
            conflicts_with_all = ["rects", "ellipses"],
        )]
        occlusions: Vec<String>,
        #[arg(
            long = "rect",
            value_name = "LEFT,TOP,WIDTH,HEIGHT",
            value_parser = parse_rect
        )]
        rects: Vec<MaskRect>,
        #[arg(
            long = "ellipse",
            value_name = "LEFT,TOP,WIDTH,HEIGHT",
            value_parser = parse_rect
        )]
        ellipses: Vec<MaskRect>,
        #[arg(long, value_name = "TEXT")]
        header: Option<String>,
        #[arg(long = "back-extra", value_name = "TEXT")]
        back_extra: Option<String>,
        #[arg(long, value_name = "TEXT")]
        comments: Option<String>,
        /// Tag to add; repeat once per tag.
        #[arg(long = "tag", value_name = "TAG")]
        tags: Vec<String>,
    },
    /// List note models available in the collection, including stock types.
    Models,
    /// Answer a card with 1-4 or again, hard, good, or easy.
    Answer {
        /// Card id to answer.
        card_id: Id,
        /// Rating as 1-4 or again, hard, good, easy.
        #[arg(value_parser = parse_rating)]
        rating: Rating,
    },
    /// Show card counts for a deck.
    Stats {
        /// Deck id or name; omit to count all decks.
        #[arg(long, value_name = "ID_OR_NAME")]
        deck: Option<DeckRef>,
    },
    /// Import an Anki package into the collection.
    Import {
        /// Anki `.apkg` or `.colpkg` package to read.
        package: PathBuf,
        /// Confirm a colpkg restore; the previous collection is backed up automatically.
        #[arg(long)]
        yes: bool,
        /// Update matching notes: if-newer, always, or never.
        #[arg(
            long,
            value_name = "WHEN",
            default_value = "if-newer",
            value_parser = parse_update_condition
        )]
        update_notes: UpdateCondition,
        /// Update matching note types: if-newer, always, or never.
        #[arg(
            long,
            value_name = "WHEN",
            default_value = "if-newer",
            value_parser = parse_update_condition
        )]
        update_notetypes: UpdateCondition,
        /// Merge fields and templates of incompatible same-id note types.
        #[arg(long)]
        merge_notetypes: bool,
        /// Skip imported card scheduling and review history.
        #[arg(long)]
        no_scheduling: bool,
        /// Keep the target's deck presets instead of importing new ones.
        #[arg(long)]
        no_deck_configs: bool,
    },
    /// Export the collection as an Anki package.
    Export {
        /// Destination `.apkg` path.
        package: PathBuf,
        /// Write a legacy package instead of the latest format.
        #[arg(long)]
        legacy: bool,
        /// Do not include scheduling information.
        #[arg(long)]
        no_scheduling: bool,
        /// Do not include deck configurations.
        #[arg(long)]
        no_deck_configs: bool,
        /// Do not include media files.
        #[arg(long)]
        no_media: bool,
        /// Overwrite an existing package.
        #[arg(long)]
        force: bool,
    },
    /// Export the collection as an Anki colpkg.
    ExportColpkg {
        /// Destination `.colpkg` path.
        package: PathBuf,
        /// Write a legacy package instead of the latest format.
        #[arg(long)]
        legacy: bool,
        /// Do not include scheduling information.
        #[arg(long)]
        no_scheduling: bool,
        /// Do not include deck configurations.
        #[arg(long)]
        no_deck_configs: bool,
        /// Do not include media files.
        #[arg(long)]
        no_media: bool,
        /// Overwrite an existing package.
        #[arg(long)]
        force: bool,
    },
    /// Check that the collection can be read.
    Check,
    /// Serve the AnkiConnect-compatible JSON-RPC API.
    Connect {
        /// TCP port to listen on; use 0 to pick a free port.
        #[arg(long, default_value_t = 8765)]
        port: u16,
    },
    /// Sync with `AnkiWeb` or show remote status.
    Sync {
        /// Show remote metadata without changing either collection.
        #[arg(long, conflicts_with_all = ["full_upload", "full_download"])]
        status: bool,
        /// Replace the remote collection with the local one.
        #[arg(long, conflicts_with_all = ["status", "full_download"])]
        full_upload: bool,
        /// Replace the local collection with the remote one.
        #[arg(long, conflicts_with_all = ["status", "full_upload"])]
        full_download: bool,
        /// Confirm a full upload or full download.
        #[arg(long)]
        yes: bool,
    },
    /// Serve the Model Context Protocol over stdio.
    Mcp,
    /// Print a shell completion script to stdout.
    Completions {
        /// Shell to generate completions for.
        #[arg(value_enum)]
        shell: Shell,
    },
}

fn parse_update_condition(value: &str) -> Result<UpdateCondition, String> {
    value.parse()
}

fn parse_rating(value: &str) -> Result<Rating, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "again" => return Ok(Rating::Again),
        "hard" => return Ok(Rating::Hard),
        "good" => return Ok(Rating::Good),
        "easy" => return Ok(Rating::Easy),
        _ => {}
    }
    let code = value.parse::<u8>().map_err(|_| invalid_rating(value))?;
    Rating::from_code(code).ok_or_else(|| invalid_rating(value))
}

fn invalid_rating(value: &str) -> String {
    format!(
        "invalid rating '{value}', expected 1, 2, 3, 4, again, hard, good, or easy"
    )
}

fn parse_limit(value: &str) -> Result<usize, String> {
    let limit = value
        .parse::<usize>()
        .map_err(|_| format!("invalid limit '{value}'"))?;
    if limit == 0 {
        return Err(String::from("limit must be at least 1"));
    }
    Ok(limit)
}

fn write_line(args: fmt::Arguments<'_>) -> CliResult<()> {
    writeln!(io::stdout().lock(), "{args}")?;
    Ok(())
}

fn write_stdout(text: &str) -> CliResult<()> {
    write!(io::stdout().lock(), "{text}")?;
    Ok(())
}

fn write_json(value: &Value) -> CliResult<()> {
    let text = serde_json::to_string(value)?;
    write_line(format_args!("{text}"))
}

const COMPLETION_ENV: &str = "_RANKI_COMPLETE";
fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .without_time()
        .init();
    if let Some(code) = complete_request() {
        return code;
    }
    let cli = Cli::parse();
    if cli.command.is_none() && !io::stdout().is_terminal() {
        return print_help_for_pipe();
    }
    if let Some(Command::Completions { shell }) = &cli.command {
        if let Err(error) = write_completions(*shell, &mut io::stdout()) {
            eprintln!("ranki: {error}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ranki: {error}");
            ExitCode::FAILURE
        }
    }
}

fn write_completions(
    shell: Shell,
    output: &mut dyn io::Write,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut command = Cli::command();
    let name = command.get_name().to_owned();
    generate(shell, &mut command, name, &mut buffer);
    match output.write_all(&buffer) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn complete_request() -> Option<ExitCode> {
    env::var_os(COMPLETION_ENV)?;
    let current_dir = env::current_dir().ok();
    match CompleteEnv::with_factory(Cli::command)
        .var(COMPLETION_ENV)
        .try_complete(env::args_os(), current_dir.as_deref())
    {
        Ok(true) => Some(ExitCode::SUCCESS),
        Ok(false) => None,
        Err(error) => error.exit(),
    }
}

fn print_help_for_pipe() -> ExitCode {
    let mut command = Cli::command();
    if let Err(error) = command.print_help() {
        eprintln!("ranki: cannot print help: {error}");
        return ExitCode::FAILURE;
    }
    println!();
    ExitCode::SUCCESS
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

/// CLI entry point with an injectable sync transport. Tests never reach HTTP.
#[expect(
    clippy::too_many_arguments,
    reason = "CLI entry point takes injected test seams"
)]
fn run_with_sync(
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
    import_snapshot: Option<ImportSnapshot>,
    json: bool,
    warn_shutdown_sync: bool,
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
    let settings = config::resolve_settings(&cli, config, paths);
    let json = cli.json;
    let collection_path = settings.paths.collection.as_path();
    #[cfg(feature = "desktop")]
    let command = cli.command.unwrap_or(Command::Gui {
        rune_args: Vec::new(),
    });
    #[cfg(not(feature = "desktop"))]
    let command = cli.command.unwrap_or(Command::Decks);
    let (import_snapshot, import_kind) = if let Command::Import {
        package,
        yes,
        ..
    } = &command
    {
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
            PackageKind::Apkg | PackageKind::Colpkg | PackageKind::Unknown => {
                detected
            }
        };
        (Some(snapshot), kind)
    } else {
        (None, PackageKind::Unknown)
    };
    let manual_sync = matches!(&command, Command::Sync { .. });
    let (auth, auto_sync_enabled) =
        sync::startup_credentials(&settings, manual_sync);
    let auto_sync = auto_sync_enabled && automatic_sync_allowed(&command);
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
            import_snapshot,
            json,
            warn_shutdown_sync,
        },
    ))
}

/// A private copy of the package an `import` command reads.
///
/// Classification and extraction both use the copy, so neither replacing the
/// package path nor rewriting it in place can change which archive is merged
/// or restored. The copy is independent bytes, not a link, because a link
/// shares the original contents.
struct ImportSnapshot {
    _directory: tempfile::TempDir,
    path: PathBuf,
}

impl ImportSnapshot {
    fn stage(package: &Path) -> CliResult<Self> {
        // Staging beside the package keeps the copy a hard link on the usual
        // filesystems. A read-only package directory falls back to the system
        // temporary directory, where the copy is written out instead.
        let beside = package
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let directory = tempfile::Builder::new()
            .prefix(".ranki-import-")
            .tempdir_in(beside)
            .or_else(|_| {
                tempfile::Builder::new().prefix(".ranki-import-").tempdir()
            })
            .map_err(|error| {
                CliError::Message(format!(
                    "import: cannot stage {}: {error}",
                    package.display()
                ))
            })?;
        let name = package
            .file_name()
            .unwrap_or_else(|| OsStr::new("package.apkg"));
        let path = directory.path().join(name);
        copy_package(package, &path)?;
        Ok(Self {
            _directory: directory,
            path,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

fn copy_package(package: &Path, path: &Path) -> CliResult<()> {
    fs::copy(package, path).map_err(|error| {
        CliError::Message(format!(
            "import: cannot read {}: {error}",
            package.display()
        ))
    })?;
    Ok(())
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
            ..
        } => {
            let options = ranki_format::ImportOptions {
                update_notes,
                update_notetypes,
                merge_notetypes,
                with_scheduling: !no_scheduling,
                with_deck_configs: !no_deck_configs,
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
            let server = connect::bind(port)?;
            connect::serve(
                &server,
                collection_path,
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
        | Command::Due { .. }
        | Command::Search { .. }
        | Command::Show { .. }
        | Command::CardInfo { .. }
        | Command::Models
        | Command::Stats { .. } => {
            let mut collection = open_existing_read_only(collection_path)?;
            run_store_command(
                &mut collection,
                command,
                &scheduler,
                media_dir,
                run.settings.math_syntax,
                run.json,
            )
        }
        Command::DeckCreate { .. }
        | Command::DeckRename { .. }
        | Command::DeckRemove { .. }
        | Command::AddNote { .. }
        | Command::NoteEdit { .. }
        | Command::AddImageOcclusion { .. } => {
            let mut collection = open_or_create(collection_path)?;
            run_store_command(
                &mut collection,
                command,
                &scheduler,
                media_dir,
                run.settings.math_syntax,
                run.json,
            )
        }
        Command::CardSuspend { .. }
        | Command::CardUnsuspend { .. }
        | Command::CardMove { .. }
        | Command::CardDelete { .. }
        | Command::NoteDelete { .. }
        | Command::Answer { .. } => {
            let mut collection = open_existing(collection_path)?;
            run_store_command(
                &mut collection,
                command,
                &scheduler,
                media_dir,
                run.settings.math_syntax,
                run.json,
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

const fn automatic_sync_allowed(command: &Command) -> bool {
    !matches!(
        command,
        Command::Mcp
            | Command::Check
            | Command::Sync { status: true, .. }
            | Command::Decks
            | Command::Due { .. }
            | Command::Search { .. }
            | Command::Show { .. }
            | Command::CardInfo { .. }
            | Command::Models
            | Command::Stats { .. }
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
const fn should_startup_sync(auto_sync: bool, deferred: bool) -> bool {
    auto_sync && !deferred
}

fn maybe_optimize(config: &mut config::Config, settings: &config::Settings) {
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
fn run_store_command(
    collection: &mut Collection,
    command: Command,
    scheduler: &FsrsScheduler,
    media_dir: &Path,
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    match command {
        Command::Decks => {
            let decks = collection.decks()?;
            if json {
                let rows = decks
                    .iter()
                    .map(|deck| json!({"id": deck.id, "name": deck.name}))
                    .collect::<Vec<_>>();
                return write_json(&json!({"decks": rows}));
            }
            for deck in decks {
                write_line(format_args!("{}\t{}", deck.id, deck.name))?;
            }
            Ok(())
        }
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
        Command::CardInfo { card_id } => print_card(collection, card_id, json),
        Command::CardSuspend { card_id } => {
            suspend_card(collection, card_id, json)
        }
        Command::CardUnsuspend { card_id } => {
            unsuspend_card(collection, card_id, json)
        }
        Command::CardMove { card_id, deck } => {
            move_card(collection, card_id, &deck, json)
        }
        Command::CardDelete { card_id } => {
            delete_card(collection, card_id, json)
        }
        Command::NoteDelete { note_id } => {
            delete_note(collection, note_id, json)
        }
        Command::AddNote {
            model,
            deck,
            fields,
            tags,
        } => {
            let mut note = build_note(collection, &model, &deck, fields, tags)?;
            note.fields =
                convert_math_fields(math_syntax, &note.fields, &[], json)?;
            for id in collection.add_note(&note)? {
                write_line(format_args!("{id}"))?;
            }
            Ok(())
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
        } => {
            let deck_id = resolve_deck(collection, &deck)?;
            add_image_occlusion(
                collection,
                media_dir,
                deck_id,
                &image,
                &occlusions,
                &shapes(&rects, &ellipses),
                header.as_deref(),
                back_extra.as_deref(),
                comments.as_deref(),
                &tags,
                math_syntax,
                json,
            )
        }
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
        | Command::Mcp
        | Command::Completions { .. } => Ok(()),
    }
}

fn math_error_json(errors: &[FieldError]) -> Value {
    json!({
        "error": "invalid math",
        "fields": errors
            .iter()
            .map(|error| json!({"field": error.field, "message": &error.message}))
            .collect::<Vec<_>>()
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "conversion takes syntax, fields, loaded state, and output mode"
)]
fn convert_math_fields(
    syntax: MathSyntax,
    fields: &[String],
    loaded: &[ranki_math::LoadedField],
    json: bool,
) -> CliResult<Vec<String>> {
    ranki_math::to_storage(syntax, fields, loaded).map_err(|errors| {
        if json {
            let _ = write_json(&math_error_json(&errors));
        }
        let messages = errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        CliError::Message(format!("invalid math: {messages}"))
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "note construction takes the model, deck, fields, and tags"
)]
fn build_note(
    collection: &mut Collection,
    model: &ModelRef,
    deck: &DeckRef,
    fields: Vec<String>,
    tags: Vec<String>,
) -> CliResult<NewNote> {
    let model_id = resolve_model(collection, model)?;
    let deck_id = resolve_deck(collection, deck)?;
    let model = collection
        .models()?
        .into_iter()
        .find(|entry| entry.id == model_id)
        .ok_or_else(|| {
            CliError::Message(format!("model not found: {model_id}"))
        })?;
    if fields.len() != model.fields.len() {
        return Err(CliError::Message(format!(
            "{} fields for {}; expected {} in order: {}",
            fields.len(),
            model.name,
            model.fields.len(),
            model.fields.join(", ")
        )));
    }
    Ok(NewNote {
        model_id,
        deck_id,
        fields,
        tags,
    })
}

struct FieldDetails {
    fields: Vec<(String, String)>,
    question: String,
}

fn field_details(
    collection: &Collection,
    ids: &[Id],
) -> CliResult<HashMap<Id, FieldDetails>> {
    let models = collection.models()?;
    let mut details = HashMap::new();
    for (card, note) in collection.cards_with_notes(ids)? {
        let model = models
            .iter()
            .find(|model| model.id == note.model_id)
            .ok_or_else(|| {
                CliError::Message(format!("model not found: {}", note.model_id))
            })?;
        let fields = model
            .fields
            .iter()
            .zip(&note.fields)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let question = note.fields.first().cloned().unwrap_or_default();
        details.insert(card.id, FieldDetails { fields, question });
    }
    Ok(details)
}

fn card_json(
    card_id: Id,
    schedule: Option<(Id, i64)>,
    details: Option<&FieldDetails>,
) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("card_id".to_owned(), json!(card_id));
    if let Some((deck_id, due)) = schedule {
        object.insert("deck_id".to_owned(), json!(deck_id));
        object.insert("due".to_owned(), json!(due));
    }
    if let Some(loaded) = details {
        let fields = loaded
            .fields
            .iter()
            .map(|(name, value)| (name.clone(), json!(value)))
            .collect::<serde_json::Map<String, Value>>();
        object.insert("fields".to_owned(), Value::Object(fields));
        object.insert("question".to_owned(), json!(loaded.question));
    }
    Value::Object(object)
}

fn print_fields(details: Option<&FieldDetails>) -> CliResult<()> {
    if let Some(loaded) = details {
        for (name, value) in &loaded.fields {
            write_line(format_args!("field\t{name}\t{value}"))?;
        }
    }
    Ok(())
}

fn load_card(
    collection: &Collection,
    card_id: Id,
) -> CliResult<ranki_model::Card> {
    collection
        .card(card_id)?
        .ok_or_else(|| CliError::Message(format!("card not found: {card_id}")))
}

const fn unsuspend_queue(card: &ranki_model::Card) -> CardQueue {
    match card.card_type {
        ranki_model::CardType::New => CardQueue::New,
        ranki_model::CardType::Learning | ranki_model::CardType::Relearning => {
            if ranki_model::Timing::is_unix_due(card.due) {
                CardQueue::Learning
            } else {
                CardQueue::DayLearning
            }
        }
        ranki_model::CardType::Review => CardQueue::Review,
    }
}

fn emit_status(json: bool, value: &Value, text: &str) -> CliResult<()> {
    if json {
        write_json(value)
    } else {
        write_line(format_args!("{text}"))
    }
}

fn suspend_card(
    collection: &mut Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    let mut card = load_card(collection, card_id)?;
    card.queue = CardQueue::Suspended;
    collection.update_card(&card, now_secs()?)?;
    emit_status(
        json,
        &json!({"action": "card-suspend", "card_id": card_id}),
        &format!("suspended\t{card_id}"),
    )
}

fn unsuspend_status(card_id: Id, unchanged: bool) -> (Value, String) {
    if unchanged {
        (
            json!({"action": "card-unsuspend", "card_id": card_id, "unchanged": true}),
            format!("unchanged\t{card_id}"),
        )
    } else {
        (
            json!({"action": "card-unsuspend", "card_id": card_id}),
            format!("unsuspended\t{card_id}"),
        )
    }
}

fn unsuspend_card(
    collection: &mut Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    let card = load_card(collection, card_id)?;
    let unchanged = card.queue != CardQueue::Suspended;
    if !unchanged {
        let mut card = card;
        card.queue = unsuspend_queue(&card);
        collection.update_card(&card, now_secs()?)?;
    }
    let (status, text) = unsuspend_status(card_id, unchanged);
    emit_status(json, &status, &text)
}

#[expect(
    clippy::too_many_arguments,
    reason = "moving takes the card, target deck, and output mode"
)]
fn move_card(
    collection: &mut Collection,
    card_id: Id,
    deck: &DeckRef,
    json: bool,
) -> CliResult<()> {
    let deck_id = resolve_deck(collection, deck)?;
    let mut card = load_card(collection, card_id)?;
    if card.original_deck_id != 0 {
        if card.original_due != 0 {
            card.due = card.original_due;
        }
        card.original_due = 0;
        if card.queue == CardQueue::Preview {
            card.queue = unsuspend_queue(&card);
        }
    }
    card.deck_id = deck_id;
    card.original_deck_id = 0;
    collection.update_card(&card, now_secs()?)?;
    emit_status(
        json,
        &json!({"action": "card-move", "card_id": card_id, "deck_id": deck_id}),
        &format!("moved\t{card_id}\t{deck_id}"),
    )
}

fn delete_card(
    collection: &mut Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    load_card(collection, card_id)?;
    collection.remove_card(card_id)?;
    emit_status(
        json,
        &json!({"action": "card-delete", "card_id": card_id}),
        &format!("deleted\t{card_id}"),
    )
}

fn delete_note(
    collection: &mut Collection,
    note_id: Id,
    json: bool,
) -> CliResult<()> {
    if collection.note(note_id)?.is_none() {
        return Err(CliError::Message(format!("note not found: {note_id}")));
    }
    if collection.card_ids_for_note(note_id)?.is_empty() {
        return Err(CliError::Message(format!("note has no cards: {note_id}")));
    }
    collection.remove_note(note_id)?;
    emit_status(
        json,
        &json!({"action": "note-delete", "note_id": note_id}),
        &format!("deleted-note\t{note_id}"),
    )
}

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "due output takes selection, paging, and output-format switches"
)]
fn print_due(
    collection: &Collection,
    deck: Option<&DeckRef>,
    limit: Option<usize>,
    long: bool,
    json: bool,
) -> CliResult<()> {
    let deck_id = deck
        .map(|selected| resolve_deck(collection, selected))
        .transpose()?;
    let cards =
        collection.due_cards(deck_id, limit.unwrap_or(20), now_secs()?)?;
    let ids = cards.iter().map(|card| card.id).collect::<Vec<_>>();
    let details = if long {
        Some(field_details(collection, &ids)?)
    } else {
        None
    };
    if json {
        let rows = cards
            .iter()
            .map(|card| {
                card_json(
                    card.id,
                    Some((card.deck_id, card.due)),
                    details.as_ref().and_then(|all| all.get(&card.id)),
                )
            })
            .collect::<Vec<_>>();
        return write_json(&json!({"cards": rows}));
    }
    for card in &cards {
        write_line(format_args!(
            "{}\t{}\t{}",
            card.id, card.deck_id, card.due
        ))?;
        print_fields(details.as_ref().and_then(|all| all.get(&card.id)))?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "search output takes paging and output-format switches"
)]
fn print_search(
    collection: &Collection,
    query: &str,
    limit: Option<usize>,
    offset: Option<usize>,
    long: bool,
    json: bool,
) -> CliResult<()> {
    let ids = match (limit, offset) {
        (None, None) => collection.find_cards(query)?,
        _ => collection.find_cards_page(
            query,
            limit.unwrap_or(20),
            offset.unwrap_or(0),
        )?,
    };
    let details = if long {
        Some(field_details(collection, &ids)?)
    } else {
        None
    };
    if json {
        let rows = ids
            .iter()
            .map(|id| {
                card_json(
                    *id,
                    None,
                    details.as_ref().and_then(|all| all.get(id)),
                )
            })
            .collect::<Vec<_>>();
        return write_json(&json!({"cards": rows}));
    }
    for id in &ids {
        write_line(format_args!("{id}"))?;
        print_fields(details.as_ref().and_then(|all| all.get(id)))?;
    }
    Ok(())
}

fn print_card(
    collection: &Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    let card = load_card(collection, card_id)?;
    let note = collection.note(card.note_id)?.ok_or_else(|| {
        CliError::Message(format!("note not found: {}", card.note_id))
    })?;
    let deck = deck_by_id(collection, card.deck_id)?;
    let model = collection
        .models()?
        .into_iter()
        .find(|model| model.id == note.model_id)
        .ok_or_else(|| {
            CliError::Message(format!("model not found: {}", note.model_id))
        })?;
    if json {
        let fields = model
            .fields
            .iter()
            .zip(&note.fields)
            .map(|(name, value)| (name.clone(), json!(value)))
            .collect::<serde_json::Map<String, Value>>();
        return write_json(&json!({
            "card": {
                "card_id": card.id,
                "note_id": card.note_id,
                "deck_id": card.deck_id,
                "ordinal": card.ordinal,
                "due": card.due
            },
            "deck": {"id": deck.id, "name": deck.name},
            "note": {
                "id": note.id,
                "model_id": note.model_id,
                "model": model.name,
                "modified": note.modified
            },
            "fields": fields
        }));
    }
    write_line(format_args!(
        "card\t{}\tnote\t{}\tdeck\t{}\tordinal\t{}\tdue\t{}",
        card.id, card.note_id, card.deck_id, card.ordinal, card.due
    ))?;
    write_line(format_args!("deck\t{}\t{}", deck.id, deck.name))?;
    write_line(format_args!(
        "note\t{}\tmodel\t{}\t{}\tmodified\t{}",
        note.id, model.id, model.name, note.modified
    ))?;
    for (name, value) in model.fields.iter().zip(&note.fields) {
        write_line(format_args!("field\t{name}\t{value}"))?;
    }
    Ok(())
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "clearing tags and JSON output are independent switches"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "editing maps one argument per note-edit option"
)]
fn print_note_edit(
    collection: &mut Collection,
    note_id: Id,
    fields: &[String],
    tags: Vec<String>,
    clear_tags: bool,
    deck: Option<&DeckRef>,
    expected_modified: Option<i64>,
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    let mut note = collection.note(note_id)?.ok_or_else(|| {
        CliError::Message(format!("note not found: {note_id}"))
    })?;
    validate_note_edit(collection, &note, fields, expected_modified)?;
    if !fields.is_empty() {
        let loaded = ranki_math::to_editor(math_syntax, &note.fields);
        note.fields = convert_math_fields(math_syntax, fields, &loaded, json)?;
    }
    if clear_tags {
        note.tags.clear();
    } else if !tags.is_empty() {
        note.tags = tags;
    }
    let deck_id = deck
        .as_ref()
        .map(|selected| resolve_deck(collection, selected))
        .transpose()?;
    collection.update_note_checked(&note, deck_id, expected_modified)?;
    let modified = collection
        .note(note_id)?
        .map(|saved| saved.modified)
        .ok_or_else(|| {
            CliError::Message(format!("note not found: {note_id}"))
        })?;
    write_line(format_args!("edited\t{note_id}\t{modified}"))?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "editing validation reads the note's model, fields, and version"
)]
fn validate_note_edit(
    collection: &Collection,
    note: &ranki_model::Note,
    fields: &[String],
    expected_modified: Option<i64>,
) -> CliResult<()> {
    if expected_modified.is_some_and(|expected| expected != note.modified) {
        return Err(CliError::Message(String::from(
            "note changed; read it again",
        )));
    }
    let Some(model) = collection
        .models()?
        .into_iter()
        .find(|model| model.id == note.model_id)
    else {
        return Err(CliError::Message(format!(
            "model not found: {}",
            note.model_id
        )));
    };
    if !fields.is_empty() && fields.len() != model.fields.len() {
        return Err(CliError::Message(format!(
            "{} fields for {}; expected {} in order: {}",
            fields.len(),
            model.name,
            model.fields.len(),
            model.fields.join(", ")
        )));
    }
    if fields.first().is_some_and(|field| field.trim().is_empty()) {
        return Err(CliError::Message(String::from(
            "first field must not be empty",
        )));
    }
    Ok(())
}

fn model_json(id: &str, model: &ranki_model::NoteModel) -> Value {
    json!({
        "id": id,
        "name": model.name,
        "fields": model.fields,
        "templates": model.templates.iter().map(|template| &template.name).collect::<Vec<_>>()
    })
}

fn print_models(collection: &Collection, json: bool) -> CliResult<()> {
    let models = collection.models()?;
    let mut rows = Vec::new();
    for model in &models {
        if json {
            rows.push(model_json(&model.id.to_string(), model));
        } else {
            print_model_line(&model.id.to_string(), model)?;
        }
    }
    let installed_names: Vec<String> = models
        .iter()
        .map(|model| model.name.to_ascii_lowercase())
        .collect();
    let installed_kinds: Vec<StockModelKind> =
        models.iter().filter_map(StockModelKind::of).collect();
    for kind in StockModelKind::ALL {
        let name = kind.name();
        if installed_names
            .iter()
            .any(|installed| installed == &name.to_ascii_lowercase())
            || installed_kinds.contains(&kind)
        {
            continue;
        }
        let model = kind.definition();
        if json {
            rows.push(model_json("stock", &model));
        } else {
            print_model_line("stock", &model)?;
        }
    }
    if json {
        return write_json(&json!({"models": rows}));
    }
    Ok(())
}

fn print_model_line(id: &str, model: &ranki_model::NoteModel) -> CliResult<()> {
    let mut line = format!(
        "{id}\t{}\t{}\t{}",
        model.name,
        model.fields.len(),
        model.templates.len()
    );
    for field in &model.fields {
        line.push('\t');
        line.push_str(field);
    }
    for template in &model.templates {
        line.push('\t');
        line.push_str(&template.name);
    }
    line.push('\n');
    write_stdout(&line)
}

#[expect(
    clippy::too_many_arguments,
    reason = "answering needs the store, card, rating, scheduler, and output mode"
)]
fn print_answer(
    collection: &mut Collection,
    card_id: Id,
    rating: Rating,
    scheduler: &FsrsScheduler,
    json: bool,
) -> CliResult<()> {
    let decision =
        answer_card(collection, card_id, rating, now_secs()?, scheduler, 0)?;
    if json {
        return write_json(&json!({
            "card_id": card_id,
            "due": decision.card.due,
            "interval": decision.revlog.interval,
            "factor": decision.card.factor,
            "ease": decision.revlog.ease
        }));
    }
    write_line(format_args!("{}\t{}", card_id, decision.card.due))
}

fn print_stats(
    collection: &Collection,
    deck: Option<&DeckRef>,
    json: bool,
) -> CliResult<()> {
    let deck_id = deck
        .map(|selected| resolve_deck(collection, selected))
        .transpose()?;
    let stats = collection.stats(deck_id, now_secs()?)?;
    if json {
        return write_json(&json!({
            "new": stats.new_cards,
            "learning": stats.learning_cards,
            "review": stats.review_cards,
            "total": stats.total_cards
        }));
    }
    write_line(format_args!(
        "new={} learning={} review={} total={}",
        stats.new_cards,
        stats.learning_cards,
        stats.review_cards,
        stats.total_cards
    ))
}

#[cfg(feature = "desktop")]
#[expect(
    clippy::too_many_arguments,
    reason = "GUI startup owns settings, config, layout, and sync scheduling inputs"
)]
fn open_gui(
    settings: &config::Settings,
    config: &config::Config,
    sync_at_startup: bool,
    startup_sync_result: &Arc<Mutex<Option<SyncOutcome>>>,
) -> CliResult<Option<config::Settings>> {
    let collection = open_or_create(&settings.paths.collection)?;
    drop(collection);
    let store = ReopeningCollection::new(&settings.paths.collection);
    let mut options = settings.clone();
    options.ui_state = config::load_ui_state();
    let saved = Arc::new(Mutex::new(config.clone()));
    let optimize_config = Arc::clone(&saved);
    let optimize_settings = settings.clone();
    thread::spawn(move || {
        let Ok(mut guard) = optimize_config.lock() else {
            return;
        };
        maybe_optimize(&mut guard, &optimize_settings);
    });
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
            || updated.sync.username != current.sync.username;
        let study_changed = config::apply_study_settings(&mut updated, current);
        let ui_changed = config::apply_ui_settings(&mut updated, current);
        let config_result = if sync_changed || study_changed || ui_changed {
            updated.sync.enabled = current.sync.enabled;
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

#[expect(
    clippy::too_many_arguments,
    reason = "CLI import takes collection, media, package, and options"
)]
fn import_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ranki_format::ImportOptions,
    json: bool,
) -> CliResult<()> {
    let report = ranki_format::import_apkg_with_options(
        package, path, media_dir, options,
    )?;
    emit_status(
        json,
        &json!({
            "action": "import",
            "notes": report.notes,
            "new": report.note_outcomes.new,
            "updated": report.note_outcomes.updated,
            "duplicate": report.note_outcomes.duplicate,
            "conflicting": report.note_outcomes.conflicting,
            "cards": report.cards,
            "media": report.media,
        }),
        &format!(
            "imported notes={} (new={} updated={} duplicate={} conflicting={}) cards={} media={}",
            report.notes,
            report.note_outcomes.new,
            report.note_outcomes.updated,
            report.note_outcomes.duplicate,
            report.note_outcomes.conflicting,
            report.cards,
            report.media
        ),
    )
}

fn has_colpkg_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("colpkg"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, sync state, package, and output mode are separate inputs"
)]
fn restore_package(
    path: &Path,
    media_dir: &Path,
    sync_state: &Path,
    package: &Path,
    json: bool,
) -> CliResult<()> {
    restore_package_to(
        &mut io::stdout().lock(),
        path,
        media_dir,
        sync_state,
        package,
        json,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, sync state, package, report writer, and output mode are separate inputs"
)]
fn restore_package_to(
    output: &mut dyn Write,
    path: &Path,
    media_dir: &Path,
    sync_state: &Path,
    package: &Path,
    json: bool,
) -> CliResult<()> {
    let staged_sync = stage_sync_state_invalidation(sync_state)?;
    // The invalidation is durable before the collection is replaced. An
    // interruption therefore leaves a state that blocks a sync of the
    // restored collection instead of uploading it over the server copy.
    if let Some(sync_state_file) = &staged_sync
        && let Err(error) = commit_sync_state_invalidation(sync_state_file)
    {
        return Err(error);
    }
    let report = match restore_colpkg(package, path, media_dir) {
        Ok(report) => report,
        Err(error) => {
            if let Some(sync_state_file) = &staged_sync {
                rollback_sync_state_invalidation(sync_state_file);
            }
            return Err(error.into());
        }
    };
    let backup = report.backup.clone();
    let line = if json {
        restore_json_status(report.media, backup.as_deref()).to_string()
    } else if let Some(backup_path) = &backup {
        format!(
            "restored media={} backup={}",
            report.media,
            backup_path.display()
        )
    } else {
        format!("restored media={}", report.media)
    };
    let written = writeln!(output, "{line}");
    if let Err(error) = written {
        return Err(CliError::Message(format!(
            "restore committed; report could not be written: {error}; do not retry the restore{}",
            backup.map_or_else(String::new, |path| format!(
                ", the backup is at {}",
                path.display()
            ))
        )));
    }
    Ok(())
}

fn restore_json_status(media: usize, backup: Option<&Path>) -> Value {
    let mut status = serde_json::Map::new();
    let _ = status.insert(String::from("action"), json!("import"));
    let _ = status.insert(String::from("media"), json!(media));
    if let Some(path) = backup {
        let _ = status
            .insert(String::from("backup"), json!(path.display().to_string()));
        // A non-UTF-8 name has no faithful string form, so scripts also get
        // the exact bytes that locate the file on disk.
        #[cfg(unix)]
        if path.to_str().is_none() {
            use std::os::unix::ffi::OsStrExt;

            let _ = status.insert(
                String::from("backup_unix_bytes"),
                json!(path.as_os_str().as_bytes()),
            );
        }
    }
    Value::Object(status)
}

struct StagedSyncState {
    temporary: PathBuf,
    path: PathBuf,
    original: Vec<u8>,
    permissions: Option<fs::Permissions>,
}

impl StagedSyncState {
    fn discard(&self) {
        let _ = fs::remove_file(&self.temporary);
    }
}

#[cfg(unix)]
fn open_sync_state_temp(
    path: &Path,
    permissions: Option<&fs::Permissions>,
) -> io::Result<fs::File> {
    let mode = permissions.map_or(0o600, |saved| saved.mode() & 0o7777);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

#[cfg(not(unix))]
fn open_sync_state_temp(
    path: &Path,
    _permissions: Option<&fs::Permissions>,
) -> io::Result<fs::File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

fn sync_state_preflight_error(
    path: &Path,
    error: impl fmt::Display,
) -> CliError {
    CliError::Message(format!(
        "sync state preflight failed for {}: {error}",
        path.display()
    ))
}

fn stage_sync_state_invalidation(
    path: &Path,
) -> CliResult<Option<StagedSyncState>> {
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(path)
        .map_err(|error| sync_state_preflight_error(path, error))?;
    let Ok(mut state) = serde_json::from_slice::<serde_json::Value>(&bytes)
    else {
        return Ok(None);
    };
    if let Some(object) = state.as_object_mut() {
        let _ = object.insert("last_scm".to_owned(), serde_json::json!(0));
        let _ =
            object.insert("last_local_mod".to_owned(), serde_json::json!(0));
        // A state without a remote stamp would otherwise take the
        // unstamped path, which can download over a restored collection.
        // A saved `None` is written as `null`, so both forms need the stamp.
        if object
            .get("last_mod")
            .is_none_or(serde_json::Value::is_null)
        {
            let _ = object.insert("last_mod".to_owned(), serde_json::json!(0));
        }
    }
    let permissions = fs::metadata(path)
        .map(|metadata| metadata.permissions())
        .ok();
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut staged = None;
    for attempt in 0..100_u32 {
        let candidate = parent.join(format!(
            ".ranki-sync-{}-{stamp}-{attempt}.tmp",
            process::id()
        ));
        match open_sync_state_temp(&candidate, permissions.as_ref()) {
            Ok(file) => {
                staged = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(sync_state_preflight_error(path, error));
            }
        }
    }
    let Some((temporary, mut file)) = staged else {
        return Err(CliError::Message(format!(
            "sync state preflight failed for {}: cannot allocate a temporary file",
            path.display()
        )));
    };
    let result = (|| -> CliResult<()> {
        let encoded = serde_json::to_vec(&state)
            .map_err(|error| sync_state_preflight_error(path, error))?;
        file.write_all(&encoded)
            .map_err(|error| sync_state_preflight_error(path, error))?;
        file.flush()
            .map_err(|error| sync_state_preflight_error(path, error))?;
        file.sync_all()
            .map_err(|error| sync_state_preflight_error(path, error))?;
        drop(file);
        if let Some(saved_permissions) = permissions.clone() {
            fs::set_permissions(&temporary, saved_permissions)
                .map_err(|error| sync_state_preflight_error(path, error))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(Some(StagedSyncState {
        temporary,
        path: path.to_owned(),
        original: bytes,
        permissions,
    }))
}

fn commit_sync_state_invalidation(staged: &StagedSyncState) -> CliResult<()> {
    if let Err(error) = fs::rename(&staged.temporary, &staged.path) {
        staged.discard();
        return Err(error.into());
    }
    // The rename must survive a crash, otherwise the collection can be
    // replaced while the pre-restore stamps are still what a sync reads.
    // The staged file is already flushed, so a directory that cannot be
    // synced is reported instead of blocking the restore.
    let parent = staged
        .path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Err(error) = sync_directory(parent) {
        eprintln!(
            "ranki: sync state directory {} could not be synced: {error}; the restore continues",
            parent.display()
        );
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(windows)]
fn sync_directory(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;

    // A directory needs FILE_FLAG_BACKUP_SEMANTICS to be opened as a handle;
    // its flush is what makes the rename durable.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let directory = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    directory.sync_all()
}

#[cfg(not(any(unix, windows)))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Puts the sync state back when a restore failed before replacing anything.
///
/// The invalidation is published before the collection changes, so a restore
/// that fails cleanly would otherwise leave the collection with sync stamps
/// that no longer describe it.
fn rollback_sync_state_invalidation(staged: &StagedSyncState) {
    let parent = staged
        .path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary =
        parent.join(format!(".ranki-sync-{}-{stamp}-undo.tmp", process::id()));
    let result = (|| -> io::Result<()> {
        let mut file =
            open_sync_state_temp(&temporary, staged.permissions.as_ref())?;
        file.write_all(&staged.original)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &staged.path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
        eprintln!(
            "ranki: sync state could not be restored at {}; the next sync asks you to reconcile the collection",
            staged.path.display()
        );
    }
}

type Exporter = fn(
    &Path,
    &Path,
    &Path,
    ExportOptions,
) -> Result<(), ranki_format::FormatError>;

#[expect(
    clippy::too_many_arguments,
    reason = "the export helper takes collection, media, package, options, and exporter"
)]
fn export_with_checkpoint(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ExportOptions,
    exporter: Exporter,
) -> CliResult<()> {
    if resolved_path(package) == resolved_path(path) {
        return Err(CliError::Message(format!(
            "export destination is the active collection: {}",
            package.display()
        )));
    }
    if fs::symlink_metadata(package).is_ok() && !options.overwrite {
        return Err(existing_export_error(package));
    }
    let collection = open_or_create(path)?;
    collection.checkpoint()?;
    collection.close()?;
    if let Err(error) = exporter(path, media_dir, package, options) {
        if !options.overwrite && fs::symlink_metadata(package).is_ok() {
            return Err(existing_export_error(package));
        }
        return Err(CliError::Message(error.to_string()));
    }
    write_line(format_args!("exported\t{}", package.display()))
}

fn existing_export_error(package: &Path) -> CliError {
    CliError::Message(format!(
        "export destination already exists: {}; pass --force to overwrite",
        package.display()
    ))
}

fn resolved_path(path: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(path) {
        return resolved;
    }
    let ancestor = path
        .ancestors()
        .find(|candidate| {
            candidate.as_os_str().is_empty()
                || fs::canonicalize(candidate).is_ok()
        })
        .unwrap_or_else(|| Path::new("."));
    let base = if ancestor.as_os_str().is_empty() {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    } else {
        fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf())
    };
    let suffix = path.strip_prefix(ancestor).unwrap_or(path);
    let mut resolved = base;
    for component in suffix.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => resolved.push(part),
            Component::RootDir | Component::Prefix(_) => {
                resolved.push(component.as_os_str());
            }
        }
    }
    resolved
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, package, and options are separate inputs"
)]
fn export_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ExportOptions,
) -> CliResult<()> {
    export_with_checkpoint(
        path,
        media_dir,
        package,
        options,
        export_apkg_with_options,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "collection, media, package, and options are separate inputs"
)]
fn export_colpkg_package(
    path: &Path,
    media_dir: &Path,
    package: &Path,
    options: ExportOptions,
) -> CliResult<()> {
    export_with_checkpoint(
        path,
        media_dir,
        package,
        options,
        export_colpkg_with_options,
    )
}

fn run_deck_command(
    collection: &mut Collection,
    command: Command,
) -> CliResult<()> {
    match command {
        Command::DeckCreate { name } => {
            let deck = collection.create_deck(&name)?;
            write_line(format_args!("created\t{}\t{}", deck.id, deck.name))?;
        }
        Command::DeckRename { deck, name } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let renamed = collection.rename_deck(deck_id, &name)?;
            write_line(format_args!(
                "renamed\t{}\t{}",
                renamed.id, renamed.name
            ))?;
        }
        Command::DeckRemove { deck, force } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let deck = deck_by_id(collection, deck_id)?;
            require_force(collection, &deck, force)?;
            collection.remove_deck(deck_id)?;
            write_line(format_args!("removed\t{}\t{}", deck.id, deck.name))?;
        }
        #[cfg(feature = "desktop")]
        Command::Gui { .. } => {}
        Command::Decks
        | Command::Due { .. }
        | Command::Search { .. }
        | Command::Show { .. }
        | Command::CardInfo { .. }
        | Command::CardSuspend { .. }
        | Command::CardUnsuspend { .. }
        | Command::CardMove { .. }
        | Command::CardDelete { .. }
        | Command::NoteDelete { .. }
        | Command::AddNote { .. }
        | Command::NoteEdit { .. }
        | Command::AddImageOcclusion { .. }
        | Command::Models
        | Command::Answer { .. }
        | Command::Stats { .. }
        | Command::Import { .. }
        | Command::Export { .. }
        | Command::ExportColpkg { .. }
        | Command::Check
        | Command::Connect { .. }
        | Command::Sync { .. }
        | Command::Mcp
        | Command::Completions { .. } => {}
    }
    Ok(())
}

fn require_force(
    collection: &Collection,
    deck: &ranki_model::Deck,
    force: bool,
) -> CliResult<()> {
    if force {
        return Ok(());
    }
    let cards = collection.stats(Some(deck.id), now_secs()?)?.total_cards;
    if cards == 0 {
        return Ok(());
    }
    Err(CliError::Message(format!(
        "deck {} ({}) has {cards} cards; pass --force to remove it",
        deck.id, deck.name
    )))
}
fn deck_by_id(collection: &Collection, id: Id) -> CliResult<ranki_model::Deck> {
    collection
        .deck_list()?
        .into_iter()
        .find(|deck| deck.id == id)
        .ok_or_else(|| CliError::Message(format!("deck not found: {id}")))
}

fn resolve_deck(collection: &Collection, deck: &DeckRef) -> CliResult<Id> {
    let id = match deck {
        DeckRef::Id(id, _) => *id,
        DeckRef::Name(name) => collection
            .deck_list()?
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .map(|entry| entry.id)
            .ok_or_else(|| {
                CliError::Message(format!("deck not found: {deck}"))
            })?,
    };
    if !collection.deck_subtree(id)?.is_empty() {
        return Ok(id);
    }
    if let DeckRef::Id(_, original) = deck {
        let named = collection
            .deck_list()?
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(original));
        if let Some(entry) = named {
            return Ok(entry.id);
        }
    }
    Err(match deck {
        DeckRef::Id(id, _) => CliError::Message(format!("deck {id} not found")),
        DeckRef::Name(_) => {
            CliError::Message(format!("deck not found: {deck}"))
        }
    })
}

fn resolve_model(
    collection: &mut Collection,
    model: &ModelRef,
) -> CliResult<Id> {
    match model {
        ModelRef::Id(id) => Ok(*id),
        ModelRef::Name(name) => {
            let existing = collection.models()?;
            if let Some(model) = existing
                .iter()
                .find(|entry| entry.name.eq_ignore_ascii_case(name))
            {
                return Ok(model.id);
            }
            let kind = StockModelKind::from_name(name).ok_or_else(|| {
                CliError::Message(format!("unknown note type: {name}"))
            })?;
            Ok(collection.ensure_model(kind)?.id)
        }
    }
}

/// `--rect`/`--ellipse` coordinates: normalized, comma separated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MaskRect {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

fn parse_rect(value: &str) -> Result<MaskRect, String> {
    let parts = value
        .split(',')
        .map(|part| part.trim().parse::<f32>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| {
            format!("expected LEFT,TOP,WIDTH,HEIGHT in 0..1, got {value}")
        })?;
    let [left, top, width, height] = parts.as_slice() else {
        return Err(format!(
            "expected LEFT,TOP,WIDTH,HEIGHT in 0..1, got {value}"
        ));
    };
    let inside = |number: &f32| (0.0..=1.0).contains(number);
    if !inside(left)
        || !inside(top)
        || !inside(width)
        || !inside(height)
        || *width <= 0.0
        || *height <= 0.0
    {
        return Err(format!("mask coordinates must stay in 0..1: {value}"));
    }
    Ok(MaskRect {
        left: *left,
        top: *top,
        width: *width,
        height: *height,
    })
}

/// Rectangles first, then ellipses, in the order the flags were given.
fn shapes(rects: &[MaskRect], ellipses: &[MaskRect]) -> Vec<OcclusionMask> {
    let rect = |mask: &MaskRect, shape: MaskShape| OcclusionMask {
        shape,
        rect: NormalizedRect {
            left: mask.left,
            top: mask.top,
            width: mask.width,
            height: mask.height,
        },
    };
    rects
        .iter()
        .map(|mask| rect(mask, MaskShape::Rect))
        .chain(ellipses.iter().map(|mask| rect(mask, MaskShape::Ellipse)))
        .collect()
}

fn occlusion_text(
    occlusions: &[String],
    masks: &[OcclusionMask],
) -> CliResult<String> {
    let built = occlusion_field(masks);
    let raw = occlusions.join("<br>");
    let occlusion = [built, raw]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("<br>");
    let parsed = parse_image_occlusion_field(&occlusion);
    if parsed.shapes.is_empty() {
        return Err(CliError::Message(
            "no image-occlusion markers found".to_owned(),
        ));
    }
    Ok(occlusion)
}

fn image_occlusion_model(collection: &mut Collection) -> CliResult<Id> {
    let model_id = resolve_model(
        collection,
        &ModelRef::Name("Image Occlusion".to_owned()),
    )?;
    let model = collection
        .models()?
        .into_iter()
        .find(|entry| entry.id == model_id)
        .ok_or_else(|| {
            CliError::Message("image occlusion model missing".into())
        })?;
    if model.fields.len() != 5 {
        return Err(CliError::Message(format!(
            "image occlusion model needs 5 fields, found {}",
            model.fields.len()
        )));
    }
    Ok(model_id)
}

fn safe_media_name(image: &Path) -> CliResult<&str> {
    let name = image
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| CliError::Message("invalid image file name".into()))?;
    if name.is_empty() || name.contains(['"', '<', '>']) {
        return Err(CliError::Message("unsafe image file name".into()));
    }
    Ok(name)
}

fn stage_image_temp(media_dir: &Path, image: &Path) -> CliResult<PathBuf> {
    let mut source = fs::File::open(image)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| CliError::Message(error.to_string()))?
        .as_nanos();
    for attempt in 0..100_u32 {
        let candidate = media_dir.join(format!(
            ".ranki-media-{}-{stamp}-{attempt}.tmp",
            process::id()
        ));
        let mut staged = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if let Err(error) = io::copy(&mut source, &mut staged) {
            let _ = fs::remove_file(&candidate);
            return Err(error.into());
        }
        return Ok(candidate);
    }
    Err(CliError::Message(
        "cannot allocate a temporary media file".into(),
    ))
}

fn reserve_media_name(
    media_dir: &Path,
    media_name: &str,
) -> CliResult<PathBuf> {
    let destination = media_dir.join(media_name);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
    {
        Ok(_) => Ok(destination),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(CliError::Message(format!(
                "media file already exists: {media_name}"
            )))
        }
        Err(error) => Err(error.into()),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the image occlusion command maps one flag per note field"
)]
fn add_image_occlusion(
    collection: &mut Collection,
    media_dir: &Path,
    deck_id: Id,
    image: &Path,
    occlusions: &[String],
    masks: &[OcclusionMask],
    header: Option<&str>,
    back_extra: Option<&str>,
    comments: Option<&str>,
    tags: &[String],
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    let occlusion = occlusion_text(occlusions, masks)?;
    let model_id = image_occlusion_model(collection)?;
    let media_name = safe_media_name(image)?;
    fs::create_dir_all(media_dir)?;
    let reserved = reserve_media_name(media_dir, media_name)?;
    let staged = match stage_image_temp(media_dir, image) {
        Ok(path) => path,
        Err(error) => {
            let _ = fs::remove_file(&reserved);
            return Err(error);
        }
    };
    let result = (|| {
        let fields = vec![
            occlusion,
            format!("<img src=\"{media_name}\">"),
            header.unwrap_or_default().to_owned(),
            back_extra.unwrap_or_default().to_owned(),
            comments.unwrap_or_default().to_owned(),
        ];
        let stored_fields =
            convert_math_fields(math_syntax, &fields, &[], json)?;
        let note = NewNote {
            model_id,
            deck_id,
            fields: stored_fields,
            tags: tags.to_vec(),
        };
        fs::copy(&staged, &reserved)?;
        let ids = collection.add_note(&note)?;
        let _ = fs::remove_file(&staged);
        Ok(ids)
    })();
    let ids = match result {
        Ok(ids) => ids,
        Err(error) => {
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_file(&reserved);
            return Err(error);
        }
    };
    for id in ids {
        write_line(format_args!("{id}"))?;
    }
    Ok(())
}

fn open_existing(path: &Path) -> CliResult<Collection> {
    Collection::open(path).map_err(|error| {
        CliError::Message(format!(
            "cannot open collection {}: {error}",
            path.display()
        ))
    })
}

fn open_existing_read_only(path: &Path) -> CliResult<Collection> {
    Collection::open_read_only(path).map_err(|error| {
        CliError::Message(format!(
            "cannot open collection {}: {error}",
            path.display()
        ))
    })
}

pub(crate) fn open_or_create(path: &Path) -> CliResult<Collection> {
    if path.exists() {
        return open_existing(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(Collection::create(path)?)
}

fn unix_i64(value: u128) -> CliResult<i64> {
    i64::try_from(value)
        .map_err(|_| CliError::Message("timestamp too large".into()))
}

pub(crate) fn now_secs() -> CliResult<i64> {
    let pinned = env::var("RANKI_DEV_NOW_SECS")
        .ok()
        .and_then(|value| value.parse::<i64>().ok());
    if let Some(seconds) = pinned {
        return Ok(seconds);
    }
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| CliError::Message(error.to_string()))?;
    unix_i64(duration.as_secs().into())
}

#[expect(
    clippy::too_many_arguments,
    reason = "the shared answer helper needs store, card, rating, time, and scheduler"
)]
pub(crate) fn answer_card<S: Store>(
    store: &mut S,
    card_id: Id,
    rating: Rating,
    now: i64,
    scheduler: &FsrsScheduler,
    answer_ms: u32,
) -> CliResult<ReviewDecision> {
    let card = store.card(card_id)?.ok_or_else(|| {
        CliError::Message(format!("card not found: {card_id}"))
    })?;
    let timing = store.timing(now)?;
    let last_review_secs = store.last_review_secs(card_id)?;
    let deck_scheduler =
        ranki_core::scheduler_for_card(scheduler, store, &card);
    let decision = deck_scheduler
        .schedule_timed(&card, rating, &timing, last_review_secs, answer_ms)
        .ok_or_else(|| {
            CliError::Message(format!("card {card_id} is not due"))
        })?;
    store.apply_review(&decision)?;
    Ok(decision)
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

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    #[cfg(unix)]
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStringExt;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::path::PathBuf;
    use std::time::Duration;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    use clap::CommandFactory;
    use clap::Parser;
    use clap_complete::aot::Shell;
    use ranki_format::export_apkg;
    use ranki_format::export_colpkg;
    use ranki_model::NewNote;
    use ranki_model::Rating;
    use ranki_model::Store as _;
    #[cfg(unix)]
    use ranki_model::config::parse as parse_config;
    use ranki_storage::Collection;
    use ranki_sync::MockResponse;
    use ranki_sync::MockTransport;
    use ranki_sync::SyncMethod;
    use serde_json::json;

    use super::Cli;
    use super::Command;
    use super::DeckRef;
    use super::FieldDetails;
    use super::card_json;
    use super::delete_card;
    use super::delete_note;
    use super::model_json;
    use super::move_card;
    use super::now_secs;
    use super::parse_rating;
    use super::run_with_sync;
    use super::should_startup_sync;
    use super::suspend_card;
    use super::unsuspend_card;
    use super::unsuspend_queue;
    use super::unsuspend_status;
    use super::write_completions;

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

    struct BrokenPipeWriter;

    impl io::Write for BrokenPipeWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FailingWriter {
        write_failed: bool,
    }

    impl io::Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            self.write_failed = true;
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn completions_ignore_broken_pipe() {
        write_completions(Shell::Bash, &mut BrokenPipeWriter).unwrap();
    }

    #[test]
    fn global_json_flag_parses_before_and_after_a_subcommand() {
        assert!(!parse(&["ranki", "decks"]).json);
        assert!(parse(&["ranki", "--json", "decks"]).json);
        assert!(parse(&["ranki", "decks", "--json"]).json);
        let help = Cli::command().render_help().to_string();
        assert!(help.contains("Output options"), "{help}");
        assert!(help.contains("--json"), "{help}");
    }

    #[test]
    fn json_lines_escape_text_and_keep_read_command_shapes() {
        let tricky = "quote \" slash \\ tab \t newline \n control \u{1}";
        let details = FieldDetails {
            fields: vec![("Front".to_owned(), tricky.to_owned())],
            question: tricky.to_owned(),
        };
        let card = card_json(9, Some((2, 42)), Some(&details));
        let line = serde_json::to_string(&card).unwrap();
        for escaped in ["\\\"", "\\\\", "\\t", "\\n", "\\u0001"] {
            assert!(line.contains(escaped), "{line}");
        }
        let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["fields"]["Front"], tricky);
        assert_eq!(parsed["question"], tricky);

        let model = ranki_model::NoteModel {
            name: "Basic".to_owned(),
            fields: vec!["Front".to_owned(), "Back".to_owned()],
            templates: vec![ranki_model::CardTemplate {
                name: "Card 1".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            model_json("1", &model),
            serde_json::json!({
                "id": "1",
                "name": "Basic",
                "fields": ["Front", "Back"],
                "templates": ["Card 1"],
            })
        );
    }

    #[test]
    fn card_management_commands_parse() {
        assert!(matches!(
            parse(&["ranki", "card-info", "7"]).command,
            Some(Command::CardInfo { card_id: 7 })
        ));
        assert!(matches!(
            parse(&["ranki", "card-suspend", "7"]).command,
            Some(Command::CardSuspend { card_id: 7 })
        ));
        assert!(matches!(
            parse(&["ranki", "card-unsuspend", "7"]).command,
            Some(Command::CardUnsuspend { card_id: 7 })
        ));
        let cli = parse(&["ranki", "card-move", "7", "--deck", "Study"]);
        assert!(matches!(
            cli.command,
            Some(Command::CardMove {
                card_id: 7,
                deck: DeckRef::Name(ref name),
            }) if name == "Study"
        ));
        assert!(matches!(
            parse(&["ranki", "card-delete", "7"]).command,
            Some(Command::CardDelete { card_id: 7 })
        ));
        assert!(matches!(
            parse(&["ranki", "note-delete", "8"]).command,
            Some(Command::NoteDelete { note_id: 8 })
        ));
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

    #[test]
    fn numeric_deck_ref_falls_back_to_a_deck_name() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let deck = store.create_deck("123").unwrap();
        let parsed = "123".parse::<DeckRef>().unwrap();
        assert_eq!(parsed, DeckRef::Id(123, "123".into()));
        assert_eq!(super::resolve_deck(&store, &parsed).unwrap(), deck.id);
    }

    #[test]
    fn unsuspend_restores_day_learning_queue() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];

        let template = store.card(card_id).unwrap().unwrap();
        let unix_due = 1_700_000_000_i64;
        let day_due = 20_i64;
        let queue_for = |card_type, due| {
            let mut card = template.clone();
            card.card_type = card_type;
            card.due = due;
            unsuspend_queue(&card)
        };
        assert_eq!(
            queue_for(ranki_model::CardType::New, day_due),
            ranki_model::CardQueue::New
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Learning, unix_due),
            ranki_model::CardQueue::Learning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Learning, day_due),
            ranki_model::CardQueue::DayLearning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Relearning, unix_due),
            ranki_model::CardQueue::Learning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Relearning, day_due),
            ranki_model::CardQueue::DayLearning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Review, day_due),
            ranki_model::CardQueue::Review
        );

        let mut card = store.card(card_id).unwrap().unwrap();
        card.card_type = ranki_model::CardType::Learning;
        card.queue = ranki_model::CardQueue::Suspended;
        card.due = day_due;
        store
            .update_card(&card, super::now_secs().unwrap())
            .unwrap();
        unsuspend_card(&mut store, card_id, true).unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::DayLearning
        );
    }

    #[test]
    fn card_mutations_update_queue_deck_and_delete_state() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        let note_id = store.card(card_id).unwrap().unwrap().note_id;

        suspend_card(&mut store, card_id, true).unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Suspended
        );
        unsuspend_card(&mut store, card_id, true).unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::New
        );

        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = ranki_model::DEFAULT_DECK_ID;
        store
            .update_card(&card, super::now_secs().unwrap())
            .unwrap();
        let other = store.create_deck("Other").unwrap();
        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("other".to_owned()),
            true,
        )
        .unwrap();
        assert_eq!(store.card(card_id).unwrap().unwrap().deck_id, other.id);

        assert_eq!(store.card(card_id).unwrap().unwrap().original_deck_id, 0);
        let card = store.card(card_id).unwrap().unwrap();
        let due = card_json(card.id, Some((card.deck_id, card.due)), None);
        assert_eq!(due["card_id"], card.id);
        assert_eq!(due["deck_id"], card.deck_id);
        assert_eq!(due["due"], card.due);

        delete_card(&mut store, card_id, true).unwrap();
        assert!(store.card(card_id).unwrap().is_none());
        assert!(store.note(note_id).unwrap().is_none());
    }

    #[test]
    fn unsuspend_card_preserves_non_suspended_queues() {
        let (status, text) = unsuspend_status(7, true);
        assert_eq!(
            status,
            serde_json::json!({
                "action": "card-unsuspend",
                "card_id": 7,
                "unchanged": true
            })
        );
        assert_eq!(text, "unchanged\t7");

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];

        for queue in [
            ranki_model::CardQueue::New,
            ranki_model::CardQueue::Learning,
            ranki_model::CardQueue::Review,
            ranki_model::CardQueue::DayLearning,
            ranki_model::CardQueue::Preview,
            ranki_model::CardQueue::Buried,
            ranki_model::CardQueue::ManuallyBuried,
        ] {
            let mut card = store.card(card_id).unwrap().unwrap();
            card.card_type = ranki_model::CardType::Review;
            card.queue = queue;
            card.due = 123;
            store.update_card(&card, 9_000_000_000).unwrap();
            let before = store.card(card_id).unwrap().unwrap();

            unsuspend_card(&mut store, card_id, true).unwrap();

            assert_eq!(
                store.card(card_id).unwrap().unwrap(),
                before,
                "{queue:?}"
            );
        }
    }

    #[test]
    fn card_move_restores_original_due_only_for_filtered_cards() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        let home = store.create_deck("Home").unwrap();
        let target = store.create_deck("Target").unwrap();

        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = home.id;
        card.due = 7;
        card.original_due = 4_321;
        store
            .update_card(&card, super::now_secs().unwrap())
            .unwrap();

        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("target".to_owned()),
            true,
        )
        .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.due, 4_321);
        assert_eq!(moved.original_due, 0);
        assert_eq!(moved.original_deck_id, 0);

        let mut card = moved;
        card.original_deck_id = 0;
        card.due = 99;
        card.original_due = 555;
        store
            .update_card(&card, super::now_secs().unwrap())
            .unwrap();

        move_card(&mut store, card_id, &DeckRef::Name("home".to_owned()), true)
            .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, home.id);
        assert_eq!(moved.due, 99);
        assert_eq!(moved.original_due, 555);
        assert_eq!(moved.original_deck_id, 0);

        let mut card = moved;
        card.original_deck_id = home.id;
        card.due = 123;
        card.original_due = 0;
        store
            .update_card(&card, super::now_secs().unwrap())
            .unwrap();

        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("target".to_owned()),
            true,
        )
        .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.due, 123);
        assert_eq!(moved.original_due, 0);
        assert_eq!(moved.original_deck_id, 0);
    }

    fn set_preview_card(
        store: &mut Collection,
        card_id: i64,
        (original_deck_id, card_type, due): (i64, ranki_model::CardType, i64),
    ) {
        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = original_deck_id;
        card.card_type = card_type;
        card.queue = ranki_model::CardQueue::Preview;
        card.due = due;
        card.original_due = 0;
        store
            .update_card(&card, super::now_secs().unwrap())
            .unwrap();
    }

    #[test]
    fn card_move_restores_study_queue_for_filtered_preview_cards() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        let home = store.create_deck("Home").unwrap();
        let target = store.create_deck("Target").unwrap();

        set_preview_card(
            &mut store,
            card_id,
            (home.id, ranki_model::CardType::New, 17),
        );
        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("target".to_owned()),
            true,
        )
        .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.original_deck_id, 0);
        assert_eq!(moved.queue, ranki_model::CardQueue::New);

        let cases = [
            (
                ranki_model::CardType::Learning,
                1_700_000_000_i64,
                ranki_model::CardQueue::Learning,
            ),
            (
                ranki_model::CardType::Learning,
                17,
                ranki_model::CardQueue::DayLearning,
            ),
            (
                ranki_model::CardType::Review,
                17,
                ranki_model::CardQueue::Review,
            ),
        ];
        for (card_type, due, expected) in cases {
            set_preview_card(&mut store, card_id, (home.id, card_type, due));
            move_card(
                &mut store,
                card_id,
                &DeckRef::Name("target".to_owned()),
                true,
            )
            .unwrap();
            assert_eq!(
                store.card(card_id).unwrap().unwrap().queue,
                expected,
                "{card_type:?} {due}"
            );
        }
    }

    #[test]
    fn card_move_keeps_preview_queue_for_cards_in_their_home_deck() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        store.create_deck("Home").unwrap();

        set_preview_card(
            &mut store,
            card_id,
            (0, ranki_model::CardType::Review, 17),
        );
        move_card(&mut store, card_id, &DeckRef::Name("home".to_owned()), true)
            .unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Preview
        );
    }

    #[test]
    fn note_delete_removes_only_the_requested_note() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let target = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["target".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap()[0];
        let kept = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["kept".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap()[0];
        let target_note = store.card(target).unwrap().unwrap().note_id;
        let kept_note = store.card(kept).unwrap().unwrap().note_id;

        delete_note(&mut store, target_note, true).unwrap();

        assert!(store.card(target).unwrap().is_none());
        assert!(store.note(target_note).unwrap().is_none());
        assert!(store.card(kept).unwrap().is_some());
        assert!(store.note(kept_note).unwrap().is_some());
    }
    #[test]
    fn note_delete_removes_every_card_of_a_multi_card_note() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let model = store
            .ensure_model(ranki_model::StockModelKind::BasicAndReversed)
            .unwrap();
        let target_ids = store
            .add_note(&NewNote {
                model_id: model.id,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["target".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        assert_eq!(target_ids.len(), 2);
        let kept_ids = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["kept".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let target_note = store.card(target_ids[0]).unwrap().unwrap().note_id;
        let kept_note = store.card(kept_ids[0]).unwrap().unwrap().note_id;

        delete_note(&mut store, target_note, true).unwrap();

        for id in target_ids {
            assert!(store.card(id).unwrap().is_none());
        }
        assert!(store.note(target_note).unwrap().is_none());
        assert_eq!(store.card_ids_for_note(kept_note).unwrap(), kept_ids);
        assert!(store.note(kept_note).unwrap().is_some());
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
        assert!(crate::open_or_create(&paths.collection).is_ok());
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
        assert!(crate::open_or_create(&paths.collection).is_ok());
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
        assert!(crate::open_or_create(&paths.collection).is_ok());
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
        assert!(crate::open_or_create(&paths.collection).is_ok());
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
        assert_eq!(state["last_scm"], 0);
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
    fn sync_disabled_commands_never_use_the_transport() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(crate::open_or_create(&paths.collection).is_ok());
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
        assert_eq!(deck, super::DeckRef::Id(2, "2".into()));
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
                model: super::ModelRef::Name(name),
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
        let masks = super::shapes(&rects, &ellipses);
        assert_eq!(
            super::occlusion_field(&masks),
            "{{c1::image-occlusion:rect:left=0.1:top=0.2:width=0.3:height=0.4}}<br>\
             {{c2::image-occlusion:rect:left=0:top=0:width=1:height=1}}<br>\
             {{c3::image-occlusion:ellipse:left=0.5:top=0.5:width=0.2:height=0.2}}"
        );
        let parsed = ranki_model::parse_image_occlusion_field(
            &super::occlusion_field(&masks),
        );
        assert_eq!(parsed.shapes.len(), 3);
        assert_eq!(parsed.shapes[2].ordinals, [3]);
    }

    #[test]
    fn add_image_occlusion_rejects_out_of_range_rects() {
        assert!(super::parse_rect("0.1,0.2,0.3").is_err());
        assert!(super::parse_rect("0.1,0.2,0.3,1.4").is_err());
        assert!(super::parse_rect("0.1,0.2,0,0.3").is_err());
        assert!(super::parse_rect("left,top,width,height").is_err());
        assert_eq!(
            super::parse_rect(" 0.25 , 0.5, 0.125, 0.25 ").map(|mask| (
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
        assert_eq!(super::shapes(&[], &[]).len(), 0);
        assert_eq!(super::occlusion_field(&[]), "");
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
                deck: Some(super::DeckRef::Id(7, _)),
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
                deck: super::DeckRef::Name(ref name),
                ..
            }) if name == "Study::Languages"
        ));
        let cli = parse(&["ranki", "stats", "--deck", "languages"]);
        assert!(matches!(
            cli.command,
            Some(Command::Stats {
                deck: Some(super::DeckRef::Name(ref name)),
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
        let data_dir = super::config::data_dir_path(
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
    #[cfg(unix)]
    #[test]
    fn key_file_enables_startup_and_shutdown_sync() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        assert!(crate::open_or_create(&paths.collection).is_ok());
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
        super::run_store_command(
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
        super::run_store_command(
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
        let error = super::run_store_command(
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

        let shape = super::math_error_json(&[super::FieldError {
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
        super::run_store_command(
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
        super::run_store_command(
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
    #[test]
    fn staged_sync_state_invalidation_replaces_the_file_without_temporaries() {
        let directory = tempfile::tempdir().unwrap();
        let state_path = directory.path().join("ranki-sync.json");
        fs::write(
            &state_path,
            serde_json::json!({
                "last_scm": 42,
                "last_local_mod": 7,
                "kept": true
            })
            .to_string(),
        )
        .unwrap();

        let staged = super::stage_sync_state_invalidation(&state_path)
            .unwrap()
            .unwrap();
        super::commit_sync_state_invalidation(&staged).unwrap();

        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        assert_eq!(state["last_scm"], 0);
        assert_eq!(state["last_local_mod"], 0);
        assert_eq!(state["kept"], true);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_restore_removes_staged_sync_state() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        fs::write(
            &paths.sync_state,
            serde_json::json!({"last_scm": 42, "kept": true}).to_string(),
        )
        .unwrap();
        let package = directory.path().join("invalid.colpkg");
        fs::write(&package, b"not a package").unwrap();
        let mut output = io::sink();

        assert!(
            super::restore_package_to(
                &mut output,
                &paths.collection,
                &paths.media_dir,
                &paths.sync_state,
                &package,
                false,
            )
            .is_err()
        );

        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.sync_state).unwrap())
                .unwrap();
        assert_eq!(state["last_scm"], 42);
        assert!(fs::read_dir(directory.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".ranki-sync-")
        }));
    }

    #[cfg(unix)]
    #[test]
    fn sync_state_preflight_failure_leaves_collection_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }
        let before = fs::read(&paths.collection).unwrap();
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({"last_scm": 42, "kept": true}).to_string(),
        )
        .unwrap();

        let permissions = fs::metadata(directory.path()).unwrap().permissions();
        fs::set_permissions(
            directory.path(),
            fs::Permissions::from_mode(0o500),
        )
        .unwrap();
        let probe = directory.path().join(".ranki-preflight-probe");
        if fs::write(&probe, b"").is_ok() {
            let _ = fs::remove_file(&probe);
            fs::set_permissions(directory.path(), permissions).unwrap();
            return;
        }
        let mut output = io::sink();
        let error = super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .unwrap_err();
        fs::set_permissions(directory.path(), permissions).unwrap();

        assert!(matches!(
            error,
            super::CliError::Io(_) | super::CliError::Message(_)
        ));
        assert_eq!(fs::read(&paths.collection).unwrap(), before);
        assert!(
            !directory
                .path()
                .join("collection.pre-restore.anki2")
                .exists()
        );
    }

    #[test]
    fn colpkg_restore_invalidates_sync_state_when_report_write_fails() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        fs::write(
            &paths.sync_state,
            serde_json::json!({
                "version": 1,
                "last_scm": 42,
                "last_local_mod": 7,
                "kept": true
            })
            .to_string(),
        )
        .unwrap();
        let mut output = FailingWriter::default();

        let error = super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .expect_err("a report that cannot be written fails the command");
        assert!(output.write_failed, "report write failure was not reached");
        let message = error.to_string();
        assert!(message.contains("restore committed"), "{message}");
        assert!(message.contains("do not retry"), "{message}");

        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&paths.sync_state).unwrap())
                .unwrap();
        assert_eq!(state["last_scm"], 0);
        assert_eq!(state["last_local_mod"], 0);
        // Without a remote stamp the sync would take the unstamped path and
        // could download over the restored collection.
        assert_eq!(state["last_mod"], 0);
        assert_eq!(state["kept"], true);
        let store = Collection::open(&paths.collection).unwrap();
        assert_eq!(store.find_cards("package front").unwrap().len(), 1);
    }

    #[test]
    fn import_snapshot_pins_the_archive_content() {
        let directory = tempfile::tempdir().unwrap();
        let package = directory.path().join("notes.apkg");
        fs::write(&package, b"original").unwrap();

        let snapshot = super::ImportSnapshot::stage(&package).unwrap();
        let staged = snapshot.path().to_path_buf();
        assert_eq!(
            staged.file_name().unwrap(),
            package.file_name().unwrap(),
            "the staged copy keeps the package name"
        );

        // Rewriting the package in place cannot change what the import reads.
        fs::write(&package, b"rewritten in place").unwrap();
        assert_eq!(fs::read(&staged).unwrap(), b"original");
        // Nor can replacing the path with a different file.
        let replacement = directory.path().join("replacement.apkg");
        fs::write(&replacement, b"replacement").unwrap();
        fs::rename(&replacement, &package).unwrap();
        assert_eq!(fs::read(&staged).unwrap(), b"original");

        drop(snapshot);
        assert!(!staged.exists(), "the staged copy is removed");
    }

    #[test]
    fn staged_invalidation_stamps_both_unstamped_forms() {
        for saved in [
            // A state that never synced omits the key.
            serde_json::json!({"last_scm": 42, "last_local_mod": 7}),
            // A saved `None` is written as null.
            serde_json::json!({"last_scm": 42, "last_local_mod": 7, "last_mod": null}),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let state_path = directory.path().join("ranki-sync.json");
            fs::write(&state_path, saved.to_string()).unwrap();

            let staged = super::stage_sync_state_invalidation(&state_path)
                .unwrap()
                .expect("staged state");
            super::commit_sync_state_invalidation(&staged).unwrap();

            let state: serde_json::Value =
                serde_json::from_slice(&fs::read(&state_path).unwrap())
                    .unwrap();
            assert_eq!(state["last_mod"], 0, "saved as {saved}");
        }
    }

    #[test]
    fn failed_restore_puts_the_sync_state_back() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let package = directory.path().join("broken.colpkg");
        // Not a ZIP, so the restore fails before the collection changes.
        fs::write(&package, b"not a package").unwrap();
        let original = serde_json::json!({
            "version": 1,
            "last_scm": 42,
            "last_local_mod": 7,
            "kept": true
        })
        .to_string();
        fs::write(&paths.sync_state, &original).unwrap();

        let mut output = Vec::new();
        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            true,
        )
        .expect_err("a broken package fails the restore");

        assert_eq!(fs::read_to_string(&paths.sync_state).unwrap(), original);
        assert_eq!(output, [] as [u8; 0], "no report for a failed restore");
        assert!(!paths.collection.exists());
        let leftovers: Vec<_> =
            fs::read_dir(paths.sync_state.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with(".ranki-sync-"))
                .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[cfg(unix)]
    #[test]
    fn open_sync_state_temp_uses_source_permissions_before_writing() {
        let directory = tempfile::tempdir().unwrap();
        let state_path = directory.path().join("ranki-sync.json");
        fs::write(&state_path, "{}").unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o400))
            .unwrap();
        let permissions = fs::metadata(&state_path).unwrap().permissions();

        let staged_path = directory.path().join(".ranki-sync-test.tmp");
        super::open_sync_state_temp(&staged_path, Some(&permissions)).unwrap();

        let mode =
            fs::metadata(&staged_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode & 0o004, 0, "staged sync state is world readable");
        assert_eq!(mode, 0o400);
    }

    #[test]
    fn colpkg_restore_json_reports_media_and_backup() {
        let directory = tempfile::tempdir().unwrap();
        let paths = ranki_model::DataPaths::new(directory.path());
        let source = directory.path().join("source.anki2");
        seeded_package_source(&source);
        let package = directory.path().join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["old front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }

        let mut output = Vec::new();
        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            true,
        )
        .unwrap();
        let rendered = String::from_utf8(output).unwrap();
        assert_eq!(rendered.lines().count(), 1, "{rendered}");
        let status: serde_json::Value =
            serde_json::from_str(rendered.trim()).unwrap();
        assert_eq!(status["action"], "import");
        assert_eq!(status["media"], 0);
        assert_eq!(
            status["backup"],
            paths
                .collection
                .with_extension("pre-restore.anki2")
                .to_str()
                .unwrap()
        );

        let mut text_output = Vec::new();
        super::restore_package_to(
            &mut text_output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            false,
        )
        .unwrap();
        let text = String::from_utf8(text_output).unwrap();
        assert!(text.starts_with("restored media=0 backup="), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn colpkg_restore_json_handles_non_utf8_backup_path() {
        let directory = tempfile::tempdir().unwrap();
        let mut name = OsString::from("bad-");
        name.push(OsString::from_vec(vec![0xff, 0xfe]));
        let non_utf8 = directory.path().join(name);
        fs::create_dir(&non_utf8).unwrap();
        let paths = ranki_model::DataPaths::new(&non_utf8);
        let source = non_utf8.join("source.anki2");
        seeded_package_source(&source);
        let package = non_utf8.join("backup.colpkg");
        export_colpkg(&source, &paths.media_dir, &package).unwrap();
        {
            let mut store = Collection::create(&paths.collection).unwrap();
            store
                .add_note(&NewNote {
                    model_id: ranki_model::DEFAULT_MODEL_ID,
                    deck_id: ranki_model::DEFAULT_DECK_ID,
                    fields: vec!["old front".to_owned(), "back".to_owned()],
                    tags: Vec::new(),
                })
                .unwrap();
        }

        let mut output = Vec::new();
        super::restore_package_to(
            &mut output,
            &paths.collection,
            &paths.media_dir,
            &paths.sync_state,
            &package,
            true,
        )
        .unwrap();
        let rendered = String::from_utf8(output).unwrap();
        let status: serde_json::Value =
            serde_json::from_str(rendered.trim()).unwrap();
        assert_eq!(status["action"], "import");
        assert_eq!(status["media"], 0);
        let expected = paths.collection.with_extension("pre-restore.anki2");
        // The plain string cannot round-trip these bytes, so the status also
        // carries them exactly.
        let bytes = status["backup_unix_bytes"]
            .as_array()
            .expect("backup bytes")
            .iter()
            .map(|value| {
                u8::try_from(value.as_u64().expect("byte value")).expect("byte")
            })
            .collect::<Vec<u8>>();
        let located = PathBuf::from(OsString::from_vec(bytes));
        assert_eq!(located, expected);
        assert!(located.is_file(), "{}", located.display());
    }

    #[cfg(unix)]
    #[test]
    fn sync_state_preflight_error_names_the_state_file() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let state_path = directory.path().join("ranki-sync.json");
        fs::write(&state_path, "{}").unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o000))
            .unwrap();
        if fs::read(&state_path).is_ok() {
            return;
        }
        let error = super::stage_sync_state_invalidation(&state_path)
            .err()
            .expect("expected sync state preflight failure")
            .to_string();
        assert!(error.contains("sync state"), "{error}");
        assert!(error.contains(&state_path.display().to_string()), "{error}");
    }
}
