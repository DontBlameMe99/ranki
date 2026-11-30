//! Clap definitions, argument value parsers, and id-or-name references for the command line.

use clap::Parser;
use clap::Subcommand;
use ranki_format::UpdateCondition;
use ranki_model::Id;
use ranki_model::Rating;
use std::fmt;
use std::fmt::Display;
use std::path::PathBuf;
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
#[command(name = "ranki", version, about = "An Anki-compatible flashcard app")]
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
    /// Turn syncing with `AnkiWeb` on for this command.
    #[arg(
        long,
        global = true,
        conflicts_with = "no_sync",
        help_heading = "Global options"
    )]
    pub sync: bool,
    /// Turn syncing with `AnkiWeb` off for this command.
    #[arg(
        long,
        global = true,
        conflicts_with = "sync",
        help_heading = "Global options"
    )]
    pub no_sync: bool,
    /// Sync at startup and shutdown when sync is enabled.
    #[arg(
        long,
        global = true,
        conflicts_with = "no_sync_auto",
        help_heading = "Global options"
    )]
    pub sync_auto: bool,
    /// Skip the automatic startup and shutdown sync.
    #[arg(
        long,
        global = true,
        conflicts_with = "sync_auto",
        help_heading = "Global options"
    )]
    pub no_sync_auto: bool,
    /// Use this `AnkiWeb` username instead of the configured one.
    #[arg(
        long,
        global = true,
        value_name = "USER",
        help_heading = "Global options"
    )]
    pub sync_username: Option<String>,
    /// Read the `AnkiWeb` host key from this file.
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help_heading = "Global options"
    )]
    pub sync_hkey_file: Option<PathBuf>,
    /// Emit machine-readable JSON for read commands.
    #[arg(long, global = true, help_heading = "Global options")]
    pub json: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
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
    DeckCreate { name: String },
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
    Show { card_id: Id },
    /// Add a note and its cards.
    AddNote {
        #[arg(
            long = "model",
            visible_alias = "model-id",
            value_name = "ID_OR_NAME"
        )]
        model: ModelRef,
        #[arg(
            long = "deck",
            visible_alias = "deck-id",
            value_name = "ID_OR_NAME"
        )]
        deck: DeckRef,
        /// Note fields in the model's field order; repeat once per field.
        #[arg(long = "field", value_name = "TEXT", allow_hyphen_values = true)]
        fields: Vec<String>,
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
        #[arg(long = "tag", value_name = "TAG")]
        tags: Vec<String>,
    },
    /// List note models available in the collection, including stock types.
    Models,
    /// Answer a card with 1-4 or again, hard, good, or easy.
    Answer {
        card_id: Id,
        #[arg(value_parser = parse_rating)]
        rating: Rating,
    },
    /// Show card counts for a deck.
    Stats {
        #[arg(long, value_name = "ID_OR_NAME")]
        deck: Option<DeckRef>,
    },
    /// Import an Anki package into the collection.
    Import {
        package: PathBuf,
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

fn parse_limit(value: &str) -> Result<usize, String> {
    let limit = value
        .parse::<usize>()
        .map_err(|_| format!("invalid limit '{value}'"))?;
    if limit == 0 {
        return Err(String::from("limit must be at least 1"));
    }
    Ok(limit)
}
