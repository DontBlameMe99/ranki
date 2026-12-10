#![expect(
    clippy::excessive_nesting,
    reason = "deck creation writes one hierarchy in a single transaction"
)]
//! Anki-compatible SQLite storage for Ranki.
//!
//! Collections use Anki's `collection.anki2` tables, so files written here can
//! be opened by Anki. Existing collections are read as they are; their schema
//! and collection JSON are never rewritten.
//!
//! # Search syntax
//!
//! [`Collection::find_cards`] accepts a subset of Anki's search bar:
//!
//! - `deck:Name` matches a deck and all of its subdecks.
//! - `tag:Name` matches a note tag.
//! - `note:Name` matches a note model name.
//! - `is:new`, `is:learn`, `is:review`, `is:suspended`, `is:buried`,
//!   `is:young`, `is:mature`, `is:leech`, `is:marked`.
//! - `prop:due`, `prop:ivl`, `prop:reps`, `prop:lapses`, `prop:secs`.
//! - `added:N`, `edited:N`, `rated:N`, `cid:ID`, `nid:ID`, and field scoped
//!   searches such as `Front:text`.
//! - Plain words match note fields. `*` matches any number of characters.
//! - Quoted text keeps spaces inside one term. Terms combine with AND, `OR`
//!   and parentheses group them, and a leading `-` negates a term or group.
//!   An unknown `key:value` operand is an error.
//!
//! All values are bound as SQL parameters.

mod anki;
mod answers;
mod check;
mod col;
mod conn;
mod decks;
mod entities;
mod exam;
mod filtered;
mod ids;
mod load_balance;
mod notes;
mod notetypes;
mod options;
mod queue;
mod records;
mod reopening;
mod restore;
mod scheduling;
mod schema;
mod search;
mod store;
mod tags;

pub use check::{CheckFix, CheckReport};
pub use ranki_model::DeckPreset;
pub use ranki_model::EffectiveDeck;
pub use ranki_model::StoreError;
pub use ranki_model::stock_models;

pub use anki::deck_kind_config_id;
pub use anki::decode_deck_name;
pub use anki::encode_deck_name;
pub use anki::local_minutes_west;
pub use anki::normal_deck_kind;
pub use anki::protobuf_floats;
pub use anki::with_deck_kind_config_id;
pub use anki::{
    checksum, checksum_and_sort_field, csum_value, html_to_text_line,
    legacy_checksum, legacy_field_text, sort_field, sort_field_with,
    strip_html, strip_html_preserving_media_filenames, stripped_field,
};
pub use col::upgrade_scheduler_v2;
pub use conn::register_collations;
pub use ids::insert_model_tables_for_import;
pub use options::{
    deck_from_json, deck_from_proto, deck_to_json, deck_to_proto,
    preset_from_json, preset_from_proto, preset_to_json, preset_to_proto,
};
pub use queue::restore_queue;
pub use records::models_from_json;
pub use records::models_from_tables_with_prefix;
pub use records::models_to_json;
pub use reopening::ReopeningCollection;
pub use schema::ANKI_DEFAULT_FSRS6_PARAMS_F64;
pub use schema::schema11_default_conf;
pub use schema::schema11_default_deck_config;
pub use tags::canonify as canonify_tags;
pub use tags::canonify_batch as canonify_tags_batch;

pub(crate) use col::col_stamp;
pub(crate) use col::parse_conf;
pub(crate) use conn::backend;
pub(crate) use conn::fnv_hash;
pub(crate) use conn::invalid;
pub(crate) use decks::deck_subtree_ids;

use decks::OptionsCache;
use decks::PresetCache;
use ranki_model::Id;
use ranki_model::Timing;
use rusqlite::Connection;
use scheduling::TimingConfig;
use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::path::PathBuf;

pub const SEARCH_SYNTAX: &str = "deck:, tag:, note:, is:new/learn/review/due/suspended/buried, plain field text, * wildcard";
pub(crate) const fn home_deck(deck_id: Id, original_deck_id: Id) -> Id {
    if original_deck_id == 0 {
        deck_id
    } else {
        original_deck_id
    }
}

type TimingNowCache = ((i64, i64), Timing);

/// An Anki collection backed by a SQLite file.
pub struct Collection {
    conn: Connection,
    scratch: Option<tempfile::TempDir>,
    path: PathBuf,
    read_only: bool,
    created: OnceCell<i64>,
    timing_config: RefCell<Option<(i64, TimingConfig)>>,
    timing_now: Cell<Option<TimingNowCache>>,
    options_cache: RefCell<Option<OptionsCache>>,
    preset_cache: RefCell<Option<PresetCache>>,
    tags_cache: RefCell<Option<TagsCache>>,
}

struct TagsCache {
    modified: i64,
    registry: Vec<String>,
    tags: Vec<String>,
}

#[cfg(test)]
mod tests;
