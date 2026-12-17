use clap::CommandFactory;
use clap::Parser;
use clap::Subcommand;
use clap_complete::CompleteEnv;
use clap_complete::aot::Shell;
use clap_complete::aot::generate;
use ranki_model::FilteredOrder;
use ranki_model::Id;
use ranki_model::Rating;
use std::env;
use std::fmt;
use std::fmt::Display;
use std::io;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use crate::commands::cards::DueArgs;
use crate::commands::decks::CreateDeckArgs;
use crate::commands::decks::FilteredCommand;
use crate::commands::decks::RemoveDeckArgs;
use crate::commands::decks::RenameDeckArgs;
use crate::commands::limits::DeckLimitsArgs;
use crate::commands::limits::RolloverArgs;
use crate::commands::notes::AddNoteArgs;
use crate::commands::notes::NoteEditArgs;
use crate::commands::occlusion::AddImageOcclusionArgs;
use crate::commands::package::CsvExportArgs;
use crate::commands::package::ImportArgs;
use crate::commands::package::PackageExportArgs;
use crate::commands::review::AnswerArgs;
use crate::commands::search::SearchArgs;
use crate::output::OutputFormat;
use crate::store::validate_daily_limit;
use crate::store::validate_rollover;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelRef {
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

impl Display for ModelRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(formatter, "{id}"),
            Self::Name(name) => write!(formatter, "{name}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeckRef {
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
pub struct Cli {
    /// Use this directory for the collection and sync state instead of the
    /// environment or desktop defaults.
    #[arg(
        long,
        global = true,
        value_name = "DIR",
        help_heading = "Global options"
    )]
    pub data_dir: Option<PathBuf>,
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
    pub bench_collection: Option<PathBuf>,
    /// Print machine-readable JSON Lines instead of text output.
    #[arg(long, global = true, help_heading = "Output options")]
    pub json: bool,
    /// Turn syncing with `AnkiWeb` on for this command.
    #[arg(
        long,
        global = true,
        conflicts_with = "no_sync",
        help_heading = "Sync options"
    )]
    pub sync: bool,
    /// Turn syncing with `AnkiWeb` off for this command.
    #[arg(
        long,
        global = true,
        conflicts_with = "sync",
        help_heading = "Sync options"
    )]
    pub no_sync: bool,
    /// Sync at startup and shutdown when sync is enabled.
    #[arg(
        long,
        global = true,
        conflicts_with = "no_sync_auto",
        help_heading = "Sync options"
    )]
    pub sync_auto: bool,
    /// Skip the automatic startup and shutdown sync.
    #[arg(
        long,
        global = true,
        conflicts_with = "sync_auto",
        help_heading = "Sync options"
    )]
    pub no_sync_auto: bool,
    /// Use this `AnkiWeb` username instead of the configured one.
    #[arg(
        long,
        global = true,
        value_name = "USER",
        help_heading = "Sync options"
    )]
    pub sync_username: Option<String>,
    /// Read the `AnkiWeb` host key from this file.
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help_heading = "Sync options"
    )]
    pub sync_hkey_file: Option<PathBuf>,
    /// Sync with this endpoint instead of the configured one.
    #[arg(
        long,
        global = true,
        value_name = "URL",
        help_heading = "Sync options"
    )]
    pub sync_endpoint: Option<String>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

impl Cli {
    pub const fn sync_enabled(&self) -> Option<bool> {
        if self.sync {
            Some(true)
        } else if self.no_sync {
            Some(false)
        } else {
            None
        }
    }

    pub const fn auto_sync(&self) -> Option<bool> {
        if self.sync_auto {
            Some(true)
        } else if self.no_sync_auto {
            Some(false)
        } else {
            None
        }
    }

    pub const fn output(&self) -> OutputFormat {
        if self.json {
            OutputFormat::Json
        } else {
            OutputFormat::Text
        }
    }
}
#[derive(Debug, Subcommand)]
pub enum Command {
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
    DeckCreate(CreateDeckArgs),
    /// Rename a deck and its subdecks.
    DeckRename(RenameDeckArgs),
    /// Create, edit, refill or empty a filtered deck.
    DeckFilter {
        #[command(subcommand)]
        command: FilteredCommand,
    },
    /// Remove a deck and its subdecks.
    DeckRemove(RemoveDeckArgs),
    /// Show a deck's daily new and review limits, or set them.
    DeckLimits(DeckLimitsArgs),
    /// Show the hour a new Anki day starts, or set it.
    Rollover(RolloverArgs),
    /// Show cards that are due.
    ///
    /// Text lines are `card_id`, `deck_id`, and due, tab separated. Due is
    /// the new-card queue position for new cards, Unix seconds for
    /// learning and preview cards, and the day number for review and
    /// day-learning cards. JSON output also carries the card queue.
    Due(DueArgs),
    /// Find cards with an Anki-style query.
    Search(SearchArgs),
    /// Inspect a card, its note, and its field values.
    #[command(visible_alias = "card-info")]
    Show {
        /// Card id to inspect.
        card_id: Id,
    },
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
    /// Return a card to the new queue, clearing its scheduling.
    CardForget {
        /// Card id to forget.
        card_id: Id,
        /// Also clear repetition and lapse counts.
        #[arg(long)]
        reset_counts: bool,
    },
    /// Reschedule a card to come due after an interval in days.
    CardReschedule {
        /// Card id to reschedule.
        card_id: Id,
        /// Interval in days from today.
        #[arg(long, visible_alias = "days", value_name = "DAYS", value_parser = parse_interval_days)]
        interval: i32,
    },
    /// Turn a card into a review card due on a date.
    CardSetDueDate {
        /// Card id to reschedule.
        card_id: Id,
        /// Due date as YYYY-MM-DD.
        #[arg(long, value_name = "DATE")]
        date: String,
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
    AddNote(AddNoteArgs),
    /// Edit a note's fields, tags, and deck in place.
    NoteEdit(NoteEditArgs),
    /// Add a built-in Image Occlusion note from an image and cloze markers.
    AddImageOcclusion(AddImageOcclusionArgs),
    /// List note models available in the collection, including stock types.
    Models,
    /// Answer a card with 1-4 or again, hard, good, or easy.
    Answer(AnswerArgs),
    /// Show due card counts for a deck.
    ///
    /// New, learning, and review are capped by today's remaining daily
    /// limits, so they match the due queue. Total counts every card.
    Stats {
        /// Deck id or name; omit to count all decks.
        #[arg(long, value_name = "ID_OR_NAME")]
        deck: Option<DeckRef>,
    },
    /// Import an Anki package into the collection.
    Import(ImportArgs),
    /// Export the collection as an Anki package.
    Export(PackageExportArgs),
    /// Export the collection as an Anki colpkg.
    ExportColpkg(PackageExportArgs),
    /// Export the collection as delimited text.
    ExportCsv(CsvExportArgs),
    /// Check that the collection can be read.
    Check {
        /// Delete orphan revlog rows and empty cards, then report what is left.
        #[arg(long)]
        fix: bool,
        /// Include missing, unreferenced, and checksum mismatched media files.
        #[arg(long)]
        media: bool,
    },
    /// Move media files nothing refers to into the trash. Without `--yes` it only reports them.
    MediaPurge {
        /// Confirm the purge. Without it, files are only listed.
        #[arg(long)]
        yes: bool,
    },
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
    /// List the packages imports recorded, apply their newer copies, or forget them.
    ///
    /// A package records itself when `ranki import` reads it. A newer copy of
    /// that file applies its note text at the start of any command that can
    /// change the collection, and when the window opens.
    Shared {
        /// Merge the newer copies now instead of waiting for the next run.
        #[arg(long, conflicts_with = "forget")]
        update: bool,
        /// Stop watching the linked packages; they no longer update themselves.
        #[arg(long)]
        forget: bool,
    },
    /// Sync once after the window closes, so quitting never waits for it.
    #[command(hide = true)]
    SyncAfterQuit,
    /// Serve the Model Context Protocol over stdio.
    Mcp,
    /// Print a shell completion script to stdout.
    Completions {
        /// Shell to generate completions for.
        #[arg(value_enum)]
        shell: Shell,
    },
}

pub fn parse_rating(value: &str) -> Result<Rating, String> {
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

pub fn parse_gather_limit(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("invalid limit '{value}'"))
}

pub fn parse_order(value: &str) -> Result<FilteredOrder, String> {
    FilteredOrder::parse(value)
        .ok_or_else(|| format!("unknown order '{value}'"))
}

pub fn parse_daily_limit(value: &str) -> Result<u32, String> {
    let limit = value
        .parse::<u32>()
        .map_err(|_| format!("invalid limit '{value}'"))?;
    validate_daily_limit(limit)
}

pub fn parse_rollover(value: &str) -> Result<u8, String> {
    let hour = value
        .parse::<u8>()
        .map_err(|_| format!("invalid rollover hour '{value}'"))?;
    validate_rollover(hour)
}

fn parse_interval_days(value: &str) -> Result<i32, String> {
    let days = value
        .parse::<i32>()
        .map_err(|_| format!("invalid interval '{value}'"))?;
    if days < 1 {
        return Err(String::from("interval must be at least 1 day"));
    }
    Ok(days)
}

pub fn parse_limit(value: &str) -> Result<usize, String> {
    let limit = value
        .parse::<usize>()
        .map_err(|_| format!("invalid limit '{value}'"))?;
    if limit == 0 {
        return Err(String::from("limit must be at least 1"));
    }
    Ok(limit)
}

const COMPLETION_ENV: &str = "_RANKI_COMPLETE";

pub fn write_completions(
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

pub fn complete_request() -> Option<ExitCode> {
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

pub fn print_help_for_pipe() -> ExitCode {
    let mut command = Cli::command();
    if let Err(error) = command.print_help() {
        let _ = writeln!(io::stderr(), "ranki: cannot print help: {error}");
        return ExitCode::FAILURE;
    }
    let _ = writeln!(io::stdout());
    ExitCode::SUCCESS
}
