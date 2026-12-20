#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
//! Collections use Anki's collection.anki2 tables; existing schema and JSON are never rewritten.
//! `find_cards` accepts the Anki search subset implemented in search.rs.
//! An unknown key:value operand is an error, and all values are bound as SQL parameters.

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
mod reschedule;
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

pub use anki::append_varint;
pub use anki::encode_deck_name;
pub use anki::local_minutes_west;
pub use anki::read_varint;
pub use anki::{
    checksum, checksum_and_sort_field, csum_value, html_to_text_line,
    sort_field, strip_html_preserving_media_filenames, stripped_field,
};
pub use conn::register_collations;
pub use decks::validate_deck_name;
pub use entities::named as named_entity;
pub use ids::ImportStamp;
pub use ids::insert_model_tables_for_import;
pub use notes::NoteUpdate;
pub use options::{
    StoredDeck, StoredPreset, deck_from_json, deck_from_proto, deck_to_json,
    deck_to_proto, preset_from_json, preset_from_proto, preset_to_json,
    preset_to_proto,
};
pub use queue::restore_queue;
pub use records::models_from_json;
pub use records::models_from_tables_with_prefix;
pub use records::models_to_json;
pub use records::text as sql_text;
pub use reopening::ReopeningCollection;
pub use scheduling::UndoReview;
pub use scheduling::due_day_for_date;
pub use schema::ANKI_DEFAULT_FSRS6_PARAMS_F64;
pub use schema::schema11_default_conf;
pub use schema::schema11_default_deck_config;
pub use search::PageRequest;
pub use tags::canonify_batch as canonify_tags_batch;

pub(crate) use conn::backend;
pub(crate) use conn::fnv_hash;
pub(crate) use conn::invalid;
pub(crate) use decks::deck_subtree_ids;

use decks::OptionsCache;
use decks::PresetCache;
use ranki_model::Card;
use ranki_model::Deck;
use ranki_model::DeckStats;
use ranki_model::Id;
use ranki_model::NoteModel;
use ranki_model::Timing;
use rusqlite::Connection;
use scheduling::TimingConfig;
use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::path::PathBuf;

pub(crate) const fn home_deck(deck_id: Id, original_deck_id: Id) -> Id {
    if original_deck_id == 0 {
        deck_id
    } else {
        original_deck_id
    }
}

type TimingNowCache = ((i64, i64), Timing);

pub struct Collection {
    conn: Connection,
    scratch: Option<tempfile::TempDir>,
    path: PathBuf,
    read_only: bool,
    created: OnceCell<i64>,
    timing_config: RefCell<Option<(i64, TimingConfig)>>,
    timing_now: Cell<[Option<TimingNowCache>; 2]>,
    options_cache: RefCell<Option<OptionsCache>>,
    preset_cache: RefCell<Option<PresetCache>>,
    tags_cache: RefCell<Option<TagsCache>>,
    deck_cache: RefCell<Option<DeckListCache>>,
    model_cache: RefCell<Option<ModelListCache>>,
    search_cache: RefCell<Option<SearchCache>>,
    stats_cache: RefCell<Option<StatsCache>>,
    due_cache: RefCell<Option<DueCache>>,
    exam_empty_at: Cell<Option<i64>>,
    layout_normalized: Cell<Option<(i64, bool)>>,
}

struct TagsCache {
    modified: i64,
    registry: Vec<String>,
    tags: Vec<String>,
}

pub struct DeckListCache {
    pub modified: i64,
    pub decks: Vec<Deck>,
}

pub struct ModelListCache {
    pub modified: i64,
    pub models: Vec<NoteModel>,
}

pub struct SearchCache {
    pub modified: i64,
    pub query: String,
    pub ids: Vec<Id>,
}

pub struct StatsCache {
    pub modified: i64,
    pub deck_id: Option<Id>,
    pub now_secs: i64,
    pub stats: DeckStats,
}

pub struct DueCache {
    pub modified: i64,
    pub collection_usn: i64,
    pub deck_id: Option<Id>,
    pub limit: usize,
    pub now_secs: i64,
    pub real_today: u32,
    pub cards: Vec<Card>,
}

#[cfg(test)]
mod tests;
