//! Clap definitions, argument value parsers, and id-or-name references for the command line.

use clap::CommandFactory;
use clap::Parser;
use clap::Subcommand;
use clap_complete::CompleteEnv;
use clap_complete::aot::Shell;
use clap_complete::aot::generate;
use ranki_format::UpdateCondition;
use ranki_model::FilteredOrder;
use ranki_model::Id;
use ranki_model::Rating;
use ranki_model::config::MAX_LIMIT;
use std::env;
use std::fmt;
use std::fmt::Display;
use std::io;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use crate::commands::occlusion::MaskRect;
use crate::commands::occlusion::parse_rect;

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
#[expect(
    clippy::struct_excessive_bools,
    reason = "mutually exclusive sync flags map directly onto CLI switches"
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
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum FilteredCommand {
    /// Create a filtered deck and fill it from its search.
    Create {
        /// Deck name; use `::` for subdecks.
        #[arg(long)]
        name: String,
        /// Anki search that selects the cards. Empty means every card.
        #[arg(long, default_value = "", allow_hyphen_values = true)]
        search: String,
        /// How many matching cards to gather.
        #[arg(long, default_value = "100", value_parser = parse_gather_limit)]
        limit: usize,
        /// The order cards are gathered and reviewed in.
        #[arg(long, default_value = "due", value_parser = parse_order)]
        order: FilteredOrder,
        /// A second search, gathered after the first one.
        #[arg(long, allow_hyphen_values = true)]
        second_search: Option<String>,
        /// How many cards the second search gathers.
        #[arg(long, default_value = "100", value_parser = parse_gather_limit)]
        second_limit: usize,
        /// Order for the second search; defaults to the first order.
        #[arg(long, value_parser = parse_order)]
        second_order: Option<FilteredOrder>,
        /// Show cards without changing their real scheduling.
        #[arg(long)]
        no_reschedule: bool,
        /// Delay before a failed card returns in preview mode, in seconds.
        #[arg(long, default_value = "60")]
        preview_again: u32,
        /// Delay before a hard card returns in preview mode, in seconds.
        #[arg(long, default_value = "600")]
        preview_hard: u32,
        /// Delay before a good card returns in preview mode, in seconds.
        #[arg(long, default_value = "0")]
        preview_good: u32,
        /// Keep the deck even when the search matches no cards.
        #[arg(long)]
        allow_empty: bool,
    },
    /// Refill a filtered deck from its saved searches.
    Rebuild {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
    /// Put every card back in its home deck.
    Empty {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
    /// Show a filtered deck's definition.
    Show {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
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
    /// Create, edit, refill or empty a filtered deck.
    DeckFilter {
        #[command(subcommand)]
        command: FilteredCommand,
    },
    /// Remove a deck and its subdecks.
    DeckRemove {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
        /// Remove decks that contain cards.
        #[arg(long)]
        force: bool,
    },
    /// Show a deck's daily new and review limits, or set them.
    DeckLimits {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
        /// New cards per day, 0 to 9999.
        #[arg(long, value_name = "N", value_parser = parse_daily_limit)]
        new: Option<u32>,
        /// Reviews per day, 0 to 9999.
        #[arg(long, value_name = "N", value_parser = parse_daily_limit)]
        reviews: Option<u32>,
    },
    /// Show the hour a new Anki day starts, or set it.
    Rollover {
        /// Hour from 0 to 23; omit to print the current hour.
        #[arg(long, value_name = "HOUR", value_parser = parse_rollover)]
        set: Option<u8>,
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
        /// Supports `deck:`, `tag:`, `note:`, `is:`, `prop:due`, `prop:ivl`,
        /// quoted text, and `*`.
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
        /// Do not copy the package's media files.
        #[arg(long)]
        no_media: bool,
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

fn parse_update_condition(value: &str) -> Result<UpdateCondition, String> {
    value.parse()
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

fn parse_gather_limit(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("invalid limit '{value}'"))
}

fn parse_order(value: &str) -> Result<FilteredOrder, String> {
    FilteredOrder::parse(value)
        .ok_or_else(|| format!("unknown order '{value}'"))
}

fn parse_daily_limit(value: &str) -> Result<u32, String> {
    let limit = value
        .parse::<u32>()
        .map_err(|_| format!("invalid limit '{value}'"))?;
    if limit > MAX_LIMIT {
        return Err(format!("limit must be between 0 and {MAX_LIMIT}"));
    }
    Ok(limit)
}

fn parse_rollover(value: &str) -> Result<u8, String> {
    let hour = value
        .parse::<u8>()
        .map_err(|_| format!("invalid rollover hour '{value}'"))?;
    if hour > 23 {
        return Err(String::from("rollover hour must be between 0 and 23"));
    }
    Ok(hour)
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

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use clap::Parser;
    use clap_complete::aot::Shell;
    use ranki_model::Rating;
    use ranki_model::Store as _;
    use ranki_storage::Collection;
    use std::io;

    use super::Cli;
    use super::Command;
    use super::DeckRef;
    use super::ModelRef;
    use super::parse_daily_limit;
    use super::parse_rating;
    use super::parse_rollover;
    use super::write_completions;
    use crate::commands::decks::resolve_deck;
    use crate::test_cli::parse;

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
    fn deck_limits_read_and_set_by_id_or_name() {
        let cli = parse(&["ranki", "deck-limits", "Study"]);
        assert!(matches!(
            cli.command,
            Some(Command::DeckLimits {
                deck: DeckRef::Name(ref name),
                new: None,
                reviews: None,
            }) if name == "Study"
        ));
        let cli = parse(&[
            "ranki",
            "deck-limits",
            "17",
            "--new",
            "5",
            "--reviews",
            "40",
        ]);
        assert!(matches!(
            cli.command,
            Some(Command::DeckLimits {
                deck: DeckRef::Id(17, _),
                new: Some(5),
                reviews: Some(40),
            })
        ));
        assert_eq!(parse_daily_limit("0").unwrap(), 0);
        assert_eq!(parse_daily_limit("9999").unwrap(), 9999);
        assert!(parse_daily_limit("10000").is_err());
        assert!(parse_daily_limit("-1").is_err());
    }

    #[test]
    fn rollover_reads_alone_and_writes_with_set() {
        assert!(matches!(
            parse(&["ranki", "rollover"]).command,
            Some(Command::Rollover { set: None })
        ));
        assert!(matches!(
            parse(&["ranki", "rollover", "--set", "9"]).command,
            Some(Command::Rollover { set: Some(9) })
        ));
        assert_eq!(parse_rollover("0").unwrap(), 0);
        assert_eq!(parse_rollover("23").unwrap(), 23);
        assert!(parse_rollover("24").is_err());
        assert!(parse_rollover("midnight").is_err());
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

    struct BrokenPipeWriter;

    impl io::Write for BrokenPipeWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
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
    fn numeric_deck_ref_falls_back_to_a_deck_name() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let deck = store.create_deck("123").unwrap();
        let parsed = "123".parse::<DeckRef>().unwrap();
        assert_eq!(parsed, DeckRef::Id(123, "123".into()));
        assert_eq!(resolve_deck(&store, &parsed).unwrap(), deck.id);
    }
}
