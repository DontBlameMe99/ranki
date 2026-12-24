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
mod col;
mod conn;
mod entities;
mod ids;
mod ops;
mod options;
mod records;
mod reopening;
mod schema;
mod store;

#[cfg(test)]
mod tests;

pub use crate::ops::check::{CheckFix, CheckReport};
pub use ranki_model::DeckPreset;
pub use ranki_model::EffectiveDeck;
pub use ranki_model::StoreError;
pub use ranki_model::stock_models;

pub use crate::anki::append_varint;
pub use crate::anki::encode_deck_name;
pub use crate::anki::local_minutes_west;
pub use crate::anki::read_varint;
pub use crate::anki::{
    checksum, checksum_and_sort_field, csum_value, html_to_text_line,
    sort_field, strip_html_preserving_media_filenames, stripped_field,
};
pub use crate::conn::register_collations;
pub use crate::entities::named as named_entity;
pub use crate::ids::ImportStamp;
pub use crate::ids::insert_model_tables_for_import;
pub use crate::ops::decks::validate_deck_name;
pub use crate::ops::notes::NoteUpdate;
pub use crate::ops::scheduling::UndoReview;
pub use crate::ops::scheduling::due_day_for_date;
pub use crate::ops::search::PageRequest;
pub use crate::ops::tags::canonify_batch as canonify_tags_batch;
pub use crate::records::models_from_json;
pub use crate::records::models_from_tables_with_prefix;
pub use crate::records::models_to_json;
pub use crate::records::text as sql_text;
pub use crate::reopening::ReopeningCollection;
pub use crate::schema::ANKI_DEFAULT_FSRS6_PARAMS_F64;
pub use crate::schema::schema11_default_conf;
pub use crate::schema::schema11_default_deck_config;
pub use ops::queue::restore_queue;
pub use options::{
    StoredDeck, StoredPreset, deck_from_json, deck_from_proto, deck_to_json,
    deck_to_proto, preset_from_json, preset_from_proto, preset_to_json,
    preset_to_proto,
};

pub(crate) use crate::conn::backend;
pub(crate) use crate::conn::fnv_hash;
pub(crate) use crate::conn::invalid;
pub(crate) use crate::ops::decks::deck_subtree_ids;

use crate::col::{
    ConfigEntry, Graves, col_mod, col_stamp, read_stamps, update_col,
    uses_deck_table, write_col_metadata, write_graves, write_modification,
};
use crate::ops::answers::{
    DuePlan, ReschedulePlan, bury_card, bury_cards, forget_cards,
    reschedule_cards, set_due_cards, suspend_card, unbury_cards, write_card,
};

use crate::ops::decks::{
    cards_in_decks, deck_card_counts, deck_creation_plan, deck_list_from,
    decks_json_without, delete_cards, delete_from_deck_table,
    record_forecast_count, rename_in_deck_table, rename_plan,
    renamed_decks_json, sql_params, stats_from_counts,
};

use crate::ids::{fresh_deck_id, fresh_id, placeholders};
use crate::ops::notes::{delete_orphan_notes, normalize_note_text};
use crate::ops::notetypes::models_with_cards;
use crate::options::f32_to_ease;

use crate::ops::queue::{next_position, set_next_position};
use crate::ops::scheduling::{
    clamped_retention, read_deck_steps, timing_config,
};

use crate::ops::search::PlainMatch;
use crate::store::{
    DeckCreation, PreparedNote, card_with_note, create_deck_entries,
    deck_json_document, decks_json_text, dedup_card_ids, due_forecast_sql,
    fill_cards_chunk, fill_notes_chunk, prepare_new_note,
    random_insert_enabled, stats_sql, take_found_cards, valid_retention,
    valid_steps,
};

use ranki_core::Store;
use ranki_model::{
    AddNoteOptions, AnkiConfig, CardWithNote, DEFAULT_DECK_ID, DeckFsrsConfig,
    DeckKind, DeckSettings, DeckSteps, DeckTotals, DueCardsQuery, DueForecast,
    ExamPlan, ExamStatus, FilteredDeck, LoadBalance, NewNote, Note,
    RemovedCards, RevLog, ReviewDecision, SchedulerClock, StockModelKind,
    TagEdit,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{
    OptionalExtension, TransactionBehavior, params, params_from_iter,
};
use serde_json::json;

use std::collections::{HashMap, HashSet};

use crate::ops::decks::OptionsCache;
use crate::ops::decks::PresetCache;
use crate::ops::scheduling::TimingConfig;
use ranki_model::Card;
use ranki_model::Deck;
use ranki_model::DeckStats;
use ranki_model::Id;
use ranki_model::NoteModel;
use ranki_model::Timing;
use rusqlite::Connection;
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

impl Store for Collection {
    fn decks(&self) -> Result<Vec<Deck>, StoreError> {
        let decks = self.deck_list()?;
        if decks.len() <= 1 {
            return Ok(decks);
        }
        let Some(default) =
            decks.iter().find(|deck| deck.id == DEFAULT_DECK_ID)
        else {
            return Ok(decks);
        };
        let child_prefix = format!("{}::", default.name);
        if decks
            .iter()
            .any(|deck| deck.name.starts_with(&child_prefix))
        {
            return Ok(decks);
        }
        let occupied = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cards WHERE did = ?1)",
                [DEFAULT_DECK_ID],
                |row| row.get::<_, bool>(0),
            )
            .map_err(backend)?;
        if occupied {
            return Ok(decks);
        }
        Ok(decks
            .into_iter()
            .filter(|deck| deck.id != DEFAULT_DECK_ID)
            .collect())
    }

    fn anki_config(&self) -> Result<AnkiConfig, StoreError> {
        let rollover = timing_config(&self.conn)?.rollover.unwrap_or(4).min(23);
        Ok(AnkiConfig { rollover })
    }

    fn set_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        self.write_rollover(hour)
    }

    fn deck_presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
        self.presets()
    }

    fn deck_fsrs_config(
        &self,
        deck_id: Id,
    ) -> Result<Option<DeckFsrsConfig>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let Some(preset) = self.preset(deck.preset_id)? else {
            return Ok(None);
        };
        Ok(Some(DeckFsrsConfig {
            params: preset.fsrs_params().to_vec(),
            maximum_interval: i32::try_from(preset.maximum_interval)
                .unwrap_or(i32::MAX),
        }))
    }

    fn write_preset(&mut self, preset: &DeckPreset) -> Result<(), StoreError> {
        Self::write_preset(self, preset)
    }

    fn exam_plans(&self) -> Result<Vec<ExamPlan>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if self.exam_empty_at.get() == Some(modified) {
            return Ok(Vec::new());
        }
        let plans = ops::exam::read_exam_plans(&self.conn)?;
        if plans.is_empty() {
            self.exam_empty_at.set(Some(modified));
        }
        Ok(plans)
    }

    fn write_exam_plan(&mut self, plan: &ExamPlan) -> Result<(), StoreError> {
        self.write_exam_plan(plan)
    }

    fn delete_exam_plan(&mut self, deck: Id) -> Result<bool, StoreError> {
        self.delete_exam_plan(deck)
    }

    fn exam_status(
        &self,
        now_secs: i64,
    ) -> Result<Vec<ExamStatus>, StoreError> {
        self.exam_status(now_secs)
    }

    fn exam_preview(
        &self,
        plan: &ExamPlan,
        now_secs: i64,
    ) -> Result<ExamStatus, StoreError> {
        self.exam_preview(plan, now_secs)
    }

    fn create_deck(&mut self, name: &str) -> Result<Deck, StoreError> {
        let requested = validate_deck_name(name)?;
        // Snapshot inside the write transaction: writing a stale decks document later would erase a concurrent deck.
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        let decks = deck_list_from(&transaction)?;
        if decks
            .iter()
            .any(|deck| deck.name.eq_ignore_ascii_case(requested))
        {
            return Err(invalid(format!("deck already exists: {requested}")));
        }
        let plan = deck_creation_plan(&decks, requested);
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let modern = uses_deck_table(&transaction, &col)?;
        let missing = plan.iter().filter(|entry| entry.1.is_none()).count();
        let next_id = fresh_deck_id(&transaction, &decks, missing)?;
        let json_decks = deck_json_document(modern, &col.decks)?;
        let mut creator = DeckCreation {
            transaction: &transaction,
            stamp: &stamp,
            modern,
            json_decks,
            next_id,
        };
        let mut created = create_deck_entries(&mut creator, &plan)?;
        let json_decks = creator.json_decks;
        let decks_json = decks_json_text(modern, json_decks.as_ref())?;
        write_col_metadata(&transaction, &stamp, decks_json.as_deref())?;
        transaction.commit().map_err(backend)?;
        let (id, name) = created.pop().ok_or_else(|| {
            StoreError::InvalidData("deck hierarchy already exists".into())
        })?;
        Ok(Deck {
            id,
            name,
            description: String::new(),
        })
    }

    fn filtered_deck(
        &self,
        deck_id: Id,
    ) -> Result<Option<FilteredDeck>, StoreError> {
        Self::filtered_deck(self, deck_id)
    }

    fn create_filtered_deck(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
    ) -> Result<(Id, usize), StoreError> {
        Self::create_filtered_deck(self, name, definition)
    }

    fn create_filtered_deck_allowing_empty(
        &mut self,
        name: &str,
        definition: &FilteredDeck,
    ) -> Result<(Id, usize), StoreError> {
        Self::create_filtered_deck_allowing_empty(self, name, definition)
    }

    fn update_filtered_deck(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<usize, StoreError> {
        Self::update_filtered_deck(self, deck_id, definition)
    }

    fn update_filtered_deck_allowing_empty(
        &mut self,
        deck_id: Id,
        definition: &FilteredDeck,
    ) -> Result<usize, StoreError> {
        Self::update_filtered_deck_allowing_empty(self, deck_id, definition)
    }

    fn rebuild_filtered_deck(
        &mut self,
        deck_id: Id,
    ) -> Result<usize, StoreError> {
        Self::rebuild_filtered_deck(self, deck_id)
    }

    fn empty_filtered_deck(
        &mut self,
        deck_id: Id,
    ) -> Result<usize, StoreError> {
        Self::empty_filtered_deck(self, deck_id)
    }

    fn remove_deck(&mut self, id: Id) -> Result<(), StoreError> {
        if id == DEFAULT_DECK_ID {
            return Err(invalid("the Default deck cannot be removed"));
        }
        if self
            .effective_decks()?
            .iter()
            .any(|deck| deck.id == id && deck.kind == DeckKind::Filtered)
        {
            self.empty_filtered_deck(id)?;
        }
        let transaction = self.conn.transaction().map_err(backend)?;
        let decks = deck_list_from(&transaction)?;
        let Some(root) = decks.iter().find(|deck| deck.id == id) else {
            return Err(StoreError::NotFound(format!("deck {id}")));
        };
        let subtree = deck_subtree_ids(&decks, &root.name);
        let (card_ids, note_ids) = cards_in_decks(&transaction, &subtree)?;
        delete_cards(&transaction, &card_ids)?;
        let deleted_notes = delete_orphan_notes(&transaction, &note_ids)?;

        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let modern = uses_deck_table(&transaction, &col)?;
        let decks_json = if modern {
            None
        } else {
            Some(decks_json_without(&col.decks, &subtree)?)
        };
        write_col_metadata(&transaction, &stamp, decks_json.as_deref())?;
        if modern {
            delete_from_deck_table(&transaction, &subtree)?;
        }
        let graves = Graves {
            cards: card_ids,
            notes: deleted_notes,
            decks: subtree,
        };
        write_graves(&transaction, &stamp, &graves)?;
        ops::exam::drop_plans(&transaction, &graves.decks)?;
        transaction.commit().map_err(backend)
    }

    fn rename_deck(&mut self, id: Id, name: &str) -> Result<Deck, StoreError> {
        let new_name = validate_deck_name(name)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let decks = deck_list_from(&transaction)?;
        let changes = rename_plan(&decks, id, new_name)?;
        let description = decks
            .iter()
            .find(|deck| deck.id == id)
            .map_or(String::new(), |deck| deck.description.clone());
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        let modern = uses_deck_table(&transaction, &col)?;
        let decks_json = if modern {
            None
        } else {
            Some(renamed_decks_json(&col.decks, &changes, &stamp)?)
        };
        write_col_metadata(&transaction, &stamp, decks_json.as_deref())?;
        if modern {
            rename_in_deck_table(&transaction, &changes, &stamp)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(Deck {
            id,
            name: new_name.into(),
            description,
        })
    }

    fn models(&self) -> Result<Vec<NoteModel>, StoreError> {
        self.model_list()
    }

    fn models_with_cards(&self) -> Result<Vec<Id>, StoreError> {
        models_with_cards(&self.conn)
    }

    fn model_note_counts(&self) -> Result<HashMap<Id, usize>, StoreError> {
        ops::notes::model_counts(&self.conn)
    }

    fn tags(&self) -> Result<Vec<String>, StoreError> {
        let modified = col_mod(&self.conn)?;
        let registry = ops::tags::registry_names(&self.conn)?;
        let cached = match self.tags_cache.borrow().as_ref() {
            Some(cache)
                if cache.modified == modified && cache.registry == registry =>
            {
                Some(cache.tags.clone())
            }
            Some(_) | None => None,
        };
        if let Some(tags) = cached {
            return Ok(tags);
        }
        let tags = ops::tags::all_from_registry(&self.conn, &registry)?;
        let _ = self.tags_cache.borrow_mut().replace(TagsCache {
            modified,
            registry,
            tags: tags.clone(),
        });
        Ok(tags)
    }

    fn ensure_model(
        &mut self,
        kind: StockModelKind,
    ) -> Result<NoteModel, StoreError> {
        self.install_model(kind)
    }

    fn tag_counts(&self) -> Result<Vec<ranki_model::TagUsage>, StoreError> {
        ops::tags::counts(&self.conn)
    }

    fn unused_tags(&self) -> Result<Vec<String>, StoreError> {
        ops::tags::unused(&self.conn)
    }

    fn rename_tag(
        &mut self,
        from: &str,
        to: &str,
    ) -> Result<usize, StoreError> {
        ops::tags::rename(&self.conn, from, to)
    }

    fn remove_tag(&mut self, tag: &str) -> Result<usize, StoreError> {
        ops::tags::remove(&self.conn, tag)
    }

    fn remove_tags(&mut self, names: &[String]) -> Result<usize, StoreError> {
        ops::tags::remove_many(&self.conn, names)
    }

    fn remove_unused_tags(&mut self) -> Result<usize, StoreError> {
        ops::tags::remove_unused(&self.conn)
    }

    fn register_tag(&mut self, tag: &str) -> Result<String, StoreError> {
        ops::tags::register(&self.conn, tag)
    }

    fn create_model(
        &mut self,
        model: &NoteModel,
    ) -> Result<NoteModel, StoreError> {
        self.add_model(model)
    }

    fn update_model(&mut self, model: &NoteModel) -> Result<(), StoreError> {
        self.save_model(model)
    }

    fn remove_model(&mut self, id: Id) -> Result<(), StoreError> {
        self.drop_model(id)
    }

    fn find_cards(&self, query: &str) -> Result<Vec<Id>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.search_cache.borrow().as_ref()
            && cache.modified == modified
            && cache.query == query
        {
            return Ok(cache.ids.clone());
        }
        let search = self.search_query_timed(query)?;
        let source = self.card_source(&search)?;
        let sql = format!(
            "SELECT c.id FROM {source} WHERE {} ORDER BY c.id",
            search.clause
        );
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(search.params), |row| {
                row.get::<_, Id>(0)
            })
            .map_err(backend)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(backend)?);
        }
        if search.clock_at.is_none() {
            *self.search_cache.borrow_mut() = Some(SearchCache {
                modified,
                query: query.to_owned(),
                ids: ids.clone(),
            });
        }
        Ok(ids)
    }

    fn browse_cards(
        &self,
        query: &str,
    ) -> Result<Vec<ranki_model::BrowseCard>, StoreError> {
        let search =
            self.search_query_timed_with(query, PlainMatch::Everywhere)?;
        let sql = format!(
            "SELECT c.id, c.did, n.sfld, c.due, c.ivl, c.reps, CASE WHEN c.queue = 2 THEN (SELECT crt FROM col WHERE id = 1) + c.due * 86400 ELSE c.due END FROM cards c JOIN notes n ON n.id = c.nid \
             WHERE {} ORDER BY c.id",
            search.clause
        );
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(search.params), |row| {
                Ok(ranki_model::BrowseCard {
                    // sfld has integer affinity, so a numeric-looking sort field comes back as a number, not text.
                    card_id: row.get(0)?,
                    deck_id: row.get(1)?,
                    sort_field: records::text(row.get::<_, SqlValue>(2)?),
                    due: row.get(3)?,
                    due_key: row.get(6)?,
                    interval: row.get(4)?,
                    reps: row.get(5)?,
                })
            })
            .map_err(backend)?;
        let mut cards = Vec::new();
        for row in rows {
            cards.push(row.map_err(backend)?);
        }
        Ok(cards)
    }

    fn due_cards(
        &self,
        query: DueCardsQuery,
        now_secs: i64,
    ) -> Result<Vec<Card>, StoreError> {
        if let Some(id) = query.deck_id
            && self
                .effective_decks()?
                .iter()
                .any(|deck| deck.id == id && deck.kind == DeckKind::Filtered)
        {
            return self.filtered_due_cards(query, now_secs);
        }
        let (modified, collection_usn): (i64, i64) = self
            .conn
            .query_row("SELECT mod, usn FROM col WHERE id = 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(backend)?;
        let timing = self.timing_full_at(now_secs, modified)?.0;
        let real_today = self
            .timing_full_at(anki::now_secs()?, modified)?
            .0
            .days_elapsed;
        if let Some(cache) = self.due_cache.borrow().as_ref()
            && cache.modified == modified
            && cache.collection_usn == collection_usn
            && cache.deck_id == query.deck_id
            && cache.limit == query.limit
            && cache.now_secs == now_secs
            && cache.real_today == real_today
        {
            return Ok(cache.cards.clone());
        }
        let (mut decks, presets) = self.queue_options()?;
        let plans = self.exam_plans()?;
        if !plans.is_empty() {
            let today = anki::local_day(now_secs)?;
            let stats = self.uncapped_deck_stats(now_secs)?;
            let limits = ops::exam::ExamLimits {
                presets: &presets,
                plans: &plans,
                stats: &stats,
                today,
                collection_day: i64::from(timing.days_elapsed),
            };
            limits.apply(&mut decks);
        }
        let lookup = ops::queue::DeckLookup::new(&decks, &presets);
        let request = ops::queue::QueueRequest {
            deck_id: query.deck_id,
            limit: query.limit,
            now_secs,
            timing,
            real_today,
        };
        let cards =
            ops::queue::gather_due_cards(&self.conn, &request, &lookup)?;
        let unchanged = self
            .conn
            .query_row("SELECT mod, usn FROM col WHERE id = 1", [], |row| {
                Ok(row.get::<_, i64>(0)? == modified
                    && row.get::<_, i64>(1)? == collection_usn)
            })
            .map_err(backend)?;
        if unchanged {
            *self.due_cache.borrow_mut() = Some(DueCache {
                modified,
                collection_usn,
                deck_id: query.deck_id,
                limit: query.limit,
                now_secs,
                real_today,
                cards: cards.clone(),
            });
        }
        Ok(cards)
    }

    fn deck_cards(&self, deck_id: Id) -> Result<Vec<Card>, StoreError> {
        let decks = self.deck_subtree(deck_id)?;
        if decks.is_empty() {
            return Ok(Vec::new());
        }
        let list = placeholders(1, decks.len());
        let sql = format!(
            "SELECT {} FROM cards WHERE did IN ({list})",
            records::CARD_COLUMNS
        );
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(
                params_from_iter(sql_params(&decks)),
                records::card_from_row,
            )
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn card(&self, id: Id) -> Result<Option<Card>, StoreError> {
        let sql = format!(
            "SELECT {} FROM cards WHERE id = ?1",
            records::CARD_COLUMNS
        );
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        statement
            .query_row([id], records::card_from_row)
            .optional()
            .map_err(backend)
    }

    fn note(&self, id: Id) -> Result<Option<ranki_model::Note>, StoreError> {
        self.conn
            .query_row(
                "SELECT id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data FROM notes \
                 WHERE id = ?1",
                [id],
                records::note_from_row,
            )
            .optional()
            .map_err(backend)
    }

    fn cards_with_notes(
        // One bound parameter per id stays under SQLite's variable limit when an unpaged search matches a whole collection.
        &self,
        ids: &[Id],
    ) -> Result<Vec<CardWithNote>, StoreError> {
        const CHUNK: usize = 1_000;
        let unique_ids: Vec<Id> = ids
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if unique_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut cards = HashMap::with_capacity(unique_ids.len());
        for chunk in unique_ids.chunks(CHUNK) {
            fill_cards_chunk(&self.conn, chunk, &mut cards)?;
        }
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        let note_ids: Vec<Id> = cards
            .values()
            .map(|card| card.note_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut notes = HashMap::with_capacity(note_ids.len());
        for chunk in note_ids.chunks(CHUNK) {
            fill_notes_chunk(&self.conn, chunk, &mut notes)?;
        }
        let loaded = ids
            .iter()
            .filter_map(|id| card_with_note(&cards, &notes, *id))
            .collect();
        Ok(loaded)
    }

    fn add_note(&mut self, note: &NewNote) -> Result<Vec<Id>, StoreError> {
        self.add_note_with_options(note, &AddNoteOptions::default())
    }

    fn add_note_with_options(
        &mut self,
        note: &NewNote,
        options: &AddNoteOptions,
    ) -> Result<Vec<Id>, StoreError> {
        let model = self.validate_new_note(note)?;
        let normalize_text = normalize_note_text(&self.conn)?;
        let prepared = prepare_new_note(note, normalize_text)?;
        let transaction = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(backend)?;
        if !options.allow_duplicate
            && prepared
                .duplicate_check(&options.duplicate_scope)
                .exists(&transaction)?
        {
            return Err(invalid("duplicate"));
        }
        let PreparedNote {
            fields, checksum, ..
        } = prepared;
        let id = fresh_id(&transaction, "notes")?;
        let guid = anki::guid(id)?;
        let modified = anki::now_secs()?;
        let sort_field = anki::sort_field_with(
            &fields,
            usize::from(model.sort_field_index),
            normalize_text,
        );
        let usn = update_col(&transaction, false)?;
        let tags = ops::tags::canonify(&note.tags, &transaction, usn)?;
        let next_position = next_position(&transaction)?;
        let random_insert = random_insert_enabled(&transaction, note.deck_id);
        transaction
            .execute(
                "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, '')",
                params![
                    id,
                    guid,
                    note.model_id,
                    modified,
                    usn,
                    anki::encode_tags(&tags),
                    anki::encode_fields(&fields),
                    sort_field,
                    anki::csum_value(checksum),
                ],
            )
            .map_err(backend)?;
        let ordinals = model.card_ordinals(&fields);
        let mut cards: Vec<Id> = Vec::with_capacity(ordinals.len());
        for (offset, ordinal) in ordinals.into_iter().enumerate() {
            let card_id = fresh_id(&transaction, "cards")?;
            let due = ops::queue::new_card_position(
                next_position,
                i64::try_from(offset).unwrap_or_default(),
                random_insert,
            );
            records::NewCardRow {
                card_id,
                note_id: id,
                deck_id: note.deck_id,
                ordinal: i64::from(ordinal),
                modified,
                usn,
                due,
            }
            .insert(&transaction)?;
            cards.push(card_id);
        }
        set_next_position(
            &transaction,
            next_position
                .saturating_add(i64::try_from(cards.len()).unwrap_or_default()),
        )?;
        transaction.commit().map_err(backend)?;
        Ok(cards)
    }

    fn update_note(
        &mut self,
        note: &Note,
        deck_id: Id,
    ) -> Result<(), StoreError> {
        self.write_note(ops::notes::NoteUpdate::new(note, Some(deck_id), None))
            .map(drop)
    }

    fn update_note_type(&mut self, note: &Note) -> Result<Vec<Id>, StoreError> {
        self.write_note(ops::notes::NoteUpdate::in_place(note))
    }

    fn edit_note_tags(
        &mut self,
        note_ids: &[Id],
        edit: &TagEdit,
    ) -> Result<usize, StoreError> {
        ops::tags::edit_note_tags(&self.conn, note_ids, edit)
    }

    fn bury_cards(&mut self, ids: &[Id]) -> Result<usize, StoreError> {
        self.with_transaction(|transaction| bury_cards(transaction, ids))
    }

    fn unbury_cards(&mut self, ids: &[Id]) -> Result<usize, StoreError> {
        self.with_transaction(|transaction| unbury_cards(transaction, ids))
    }

    fn forget_cards(
        &mut self,
        ids: &[Id],
        reset_counts: bool,
    ) -> Result<usize, StoreError> {
        self.with_transaction(|transaction| {
            forget_cards(transaction, ids, reset_counts)
        })
    }

    fn reschedule_cards(
        &mut self,
        ids: &[Id],
        interval_days: i32,
    ) -> Result<usize, StoreError> {
        let timing = self.timing(anki::now_secs()?)?;
        let wanted = i64::from(timing.days_elapsed)
            .saturating_add(i64::from(interval_days));
        if wanted > i64::from(i32::MAX) {
            return Err(invalid("reschedule due day is out of range"));
        }
        let due_day = timing.due_from_days(interval_days);
        self.with_transaction(|transaction| {
            reschedule_cards(
                transaction,
                ids,
                &ReschedulePlan {
                    interval_days,
                    due_day,
                },
            )
        })
    }

    fn set_due_cards(
        &mut self,
        ids: &[Id],
        due_day: i64,
    ) -> Result<usize, StoreError> {
        if due_day < 0 {
            return Err(invalid("due day is before the collection start"));
        }
        let timing = self.timing(anki::now_secs()?)?;
        let today = i64::from(timing.days_elapsed);
        self.with_transaction(|transaction| {
            set_due_cards(transaction, ids, &DuePlan { due_day, today })
        })
    }

    fn card_history(
        &self,
        card_id: Id,
        limit: usize,
    ) -> Result<Vec<RevLog>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type \
                 FROM revlog WHERE cid = ?1 ORDER BY id DESC LIMIT ?2",
            )
            .map_err(backend)?;
        let rows = statement
            .query_map(
                params![card_id, i64::try_from(limit).unwrap_or(i64::MAX)],
                records::revlog_from_row,
            )
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn last_reviews(&self, ids: &[Id]) -> Result<HashMap<Id, i64>, StoreError> {
        let mut reviews: HashMap<Id, i64> = HashMap::new();
        if ids.is_empty() {
            return Ok(reviews);
        }
        let placeholders = placeholders(1, ids.len());
        let sql = format!(
            "SELECT cid, MAX(id) FROM revlog WHERE cid IN ({placeholders}) \
             AND ease BETWEEN 1 AND 4 AND (type != 3 OR factor != 0) GROUP BY cid"
        );
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(ids.iter()), |row| {
                Ok((row.get::<_, Id>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(backend)?;
        for row in rows {
            let (card_id, millis) = row.map_err(backend)?;
            let _ = reviews.insert(card_id, millis.div_euclid(1_000));
        }
        Ok(reviews)
    }

    fn remove_card(&mut self, id: Id) -> Result<(), StoreError> {
        let Some(card) = self.card(id)? else {
            return Err(StoreError::NotFound(format!("card {id}")));
        };
        let transaction = self.conn.transaction().map_err(backend)?;
        delete_cards(&transaction, &[id])?;
        let deleted_notes = delete_orphan_notes(&transaction, &[card.note_id])?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        write_modification(&transaction, &stamp)?;
        write_graves(
            &transaction,
            &stamp,
            &Graves {
                cards: vec![id],
                notes: deleted_notes,
                decks: Vec::new(),
            },
        )?;
        transaction.commit().map_err(backend)
    }

    fn remove_cards(&mut self, ids: &[Id]) -> Result<RemovedCards, StoreError> {
        if ids.is_empty() {
            return Ok(RemovedCards::default());
        }
        let unique = dedup_card_ids(ids);
        let list = placeholders(1, unique.len());
        let sql = format!(
            "SELECT {} FROM cards WHERE id IN ({list})",
            records::CARD_COLUMNS
        );
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(
                params_from_iter(sql_params(&unique)),
                records::card_from_row,
            )
            .map_err(backend)?;
        let mut found = HashMap::with_capacity(unique.len());
        for row in rows {
            let card: Card = row.map_err(backend)?;
            let _ = found.insert(card.id, card);
        }
        drop(statement);
        let cards = take_found_cards(&unique, &mut found)?;
        let transaction = self.conn.transaction().map_err(backend)?;
        let removed = ops::restore::take_removed(&transaction, &cards)?;
        let col = records::read_col(&transaction)?;
        let stamp = col_stamp(&col)?;
        write_modification(&transaction, &stamp)?;
        write_graves(
            &transaction,
            &stamp,
            &Graves {
                cards: removed.cards.iter().map(|card| card.id).collect(),
                notes: removed.notes.iter().map(|note| note.id).collect(),
                decks: Vec::new(),
            },
        )?;
        transaction.commit().map_err(backend)?;
        Ok(removed)
    }

    fn restore_removed(
        &mut self,
        removed: &RemovedCards,
    ) -> Result<(), StoreError> {
        self.with_transaction(|transaction| {
            ops::restore::restore_removed(transaction, removed)
        })
    }

    fn apply_review(
        &mut self,
        decision: &ReviewDecision,
    ) -> Result<Id, StoreError> {
        self.apply_review_with_leech(decision, false)
            .map(|applied| applied.log_id)
    }

    fn update_card(
        &mut self,
        card: &Card,
        now_secs: i64,
    ) -> Result<(), StoreError> {
        self.with_transaction(|transaction| {
            write_card(transaction, card, now_secs)
        })
    }

    fn suspend_card(&mut self, card: &Card) -> Result<(), StoreError> {
        let now = anki::now_secs()?;
        self.with_transaction(|transaction| {
            suspend_card(transaction, card, now)
        })
    }

    fn bury_card(&mut self, card: &Card) -> Result<(), StoreError> {
        let now = anki::now_secs()?;
        self.with_transaction(|transaction| bury_card(transaction, card, now))
    }

    fn undo_review(
        &mut self,
        before: &Card,
        revlog_id: Id,
    ) -> Result<bool, StoreError> {
        self.undo_review_impl(UndoReview {
            before,
            revlog_id,
            answer_day: None,
            leech_tag_added: false,
        })
    }

    fn stats(
        &self,
        deck_id: Option<Id>,
        now_secs: i64,
    ) -> Result<DeckStats, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.stats_cache.borrow().as_ref()
            && cache.modified == modified
            && cache.deck_id == deck_id
            && cache.now_secs == now_secs
        {
            return Ok(cache.stats);
        }
        let filter = self.deck_filter(deck_id)?;
        if filter.missing {
            return Ok(DeckStats::default());
        }
        let (timing, config) = self.timing_full_at(now_secs, modified)?;
        let today = i64::from(timing.days_elapsed);
        let learn_cutoff = now_secs.saturating_add(config.learn_ahead);
        let (deck_and, deck_where) = if filter.params.is_empty() {
            (String::new(), String::new())
        } else {
            let list = placeholders(3, filter.params.len());
            (
                format!("AND c.did IN ({list})"),
                format!("WHERE c.did IN ({list})"),
            )
        };
        let sql = stats_sql(&deck_and, &deck_where);
        let mut parameters =
            vec![SqlValue::Integer(learn_cutoff), SqlValue::Integer(today)];
        parameters.extend(filter.params);
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let counts: (i64, i64, i64, i64) = statement
            .query_row(params_from_iter(parameters), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .map_err(backend)?;
        let stats = stats_from_counts((
            Some(counts.0),
            Some(counts.1),
            Some(counts.2),
            counts.3,
        ));
        *self.stats_cache.borrow_mut() = Some(StatsCache {
            modified,
            deck_id,
            now_secs,
            stats,
        });
        Ok(stats)
    }

    fn due_forecast(
        &self,
        days: usize,
        now_secs: i64,
    ) -> Result<DueForecast, StoreError> {
        let mut counts = vec![0_usize; days];
        if days == 0 {
            return Ok(DueForecast {
                counts,
                done_today: 0,
            });
        }
        let timing = self.timing(now_secs)?;
        let today = i64::from(timing.days_elapsed);
        let last = i64::try_from(days)
            .map_err(|_| invalid("forecast too long"))?
            .saturating_sub(1);
        let horizon = today
            .checked_add(last)
            .ok_or_else(|| invalid("forecast overflow"))?;
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
        let sql = due_forecast_sql();
        let mut statement = self.conn.prepare_cached(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params![today, learn_cutoff, horizon], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(backend)?;
        for row in rows {
            let (day, count) = row.map_err(backend)?;
            let offset = usize::try_from(day.saturating_sub(today))
                .unwrap_or(usize::MAX);
            record_forecast_count(&mut counts, offset, count);
        }
        // Today shows what is left under today's daily limits, the same
        // capped count the deck stats report as due. New cards have no
        // scheduled day, so they only appear here. Later days keep their
        // scheduled counts.
        let capped = self.capped_stats(None, now_secs)?;
        let due_today = capped
            .new_cards
            .saturating_add(capped.learning_cards)
            .saturating_add(capped.review_cards);
        if let Some(slot) = counts.first_mut() {
            *slot = due_today;
        }
        let day_start_ms = timing
            .next_day_at
            .saturating_sub(86_400)
            .saturating_mul(1_000);
        let done_count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(DISTINCT cid) FROM revlog \
             WHERE id > ?1 AND type NOT IN (4, 5)",
                [day_start_ms],
                |row| row.get(0),
            )
            .map_err(backend)?;
        let done_today = usize::try_from(done_count).unwrap_or(usize::MAX);
        Ok(DueForecast { counts, done_today })
    }

    fn deck_stats(&self, now_secs: i64) -> Result<DeckTotals, StoreError> {
        let timing = self.timing(now_secs)?;
        let today = i64::from(timing.days_elapsed);
        let learn_cutoff = now_secs.saturating_add(self.learn_ahead_secs()?);
        let own = deck_card_counts(&self.conn, today, learn_cutoff)?;
        let (decks, presets) = self.queue_options()?;
        let lookup = ops::queue::DeckLookup::new(&decks, &presets);
        let totals = ops::queue::QueueTotals::new(
            &self.conn,
            &lookup,
            timing.days_elapsed,
        )
        .capped(&own);
        Ok(decks
            .iter()
            .map(|deck| {
                (deck.id, totals.get(&deck.id).copied().unwrap_or_default())
            })
            .collect())
    }
    fn review_history(&self) -> Result<Vec<RevLog>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type \
                 FROM revlog ORDER BY cid, id",
            )
            .map_err(backend)?;
        let rows = statement
            .query_map([], records::revlog_from_row)
            .map_err(backend)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(backend)
    }

    fn review_count_since(&self, cutoff_ms: i64) -> Result<u32, StoreError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM revlog WHERE id > ?1",
                [cutoff_ms],
                |row| row.get(0),
            )
            .map_err(backend)?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    fn deck_steps(&self, deck_id: Id) -> Result<DeckSteps, StoreError> {
        read_deck_steps(&self.conn, deck_id)
    }

    fn preset_for_deck(
        &self,
        deck_id: Id,
    ) -> Result<Option<DeckPreset>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(preset_id) = decks
            .iter()
            .find(|deck| deck.id == deck_id)
            .map(|deck| deck.preset_id)
        else {
            return Ok(None);
        };
        self.preset(preset_id)
    }
    fn max_taken_secs(&self, deck_id: Id) -> Result<u32, StoreError> {
        let decks = self.effective_decks()?;
        let Some(preset_id) = decks
            .iter()
            .find(|deck| deck.id == deck_id)
            .map(|deck| deck.preset_id)
        else {
            return Ok(60);
        };
        Ok(self
            .preset(preset_id)?
            .map_or(60, |preset| preset.max_taken_secs))
    }

    fn desired_retention(
        &self,
        deck_id: Id,
    ) -> Result<Option<f32>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let preset = self.preset(deck.preset_id)?;
        let retention = deck
            .overrides
            .desired_retention
            .or_else(|| preset.as_ref().map(|item| item.desired_retention))
            .unwrap_or(0.9);
        Ok(Some(clamped_retention(retention)))
    }

    fn initial_ease(&self, deck_id: Id) -> Result<Option<u32>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(preset_id) = decks
            .iter()
            .find(|deck| deck.id == deck_id)
            .map(|deck| deck.preset_id)
        else {
            return Ok(None);
        };
        Ok(self
            .preset(preset_id)?
            .map(|preset| u32::from(f32_to_ease(preset.initial_ease))))
    }

    fn load_balance(
        &self,
        card: &Card,
        timing: &Timing,
    ) -> Result<Option<LoadBalance>, StoreError> {
        self.load_balance_window(card, timing)
    }

    fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        Self::load_balancer_enabled(self)
    }

    fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        Self::fsrs_enabled(self)
    }

    fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
        Self::collection_warnings(self)
    }

    fn deck_settings(
        &self,
        deck_id: Id,
    ) -> Result<Option<DeckSettings>, StoreError> {
        let decks = self.effective_decks()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(None);
        };
        let Some(preset) = self.preset(deck.preset_id)? else {
            return Ok(None);
        };
        Ok(Some(DeckSettings {
            new_per_day: deck.overrides.new_limit.unwrap_or(preset.new_per_day),
            reviews_per_day: deck
                .overrides
                .review_limit
                .unwrap_or(preset.reviews_per_day),
            learning_steps: preset.learning_steps.clone(),
            relearning_steps: preset.relearning_steps.clone(),
            desired_retention: clamped_retention(
                deck.overrides
                    .desired_retention
                    .unwrap_or(preset.desired_retention),
            ),
        }))
    }

    fn write_deck_settings(
        &mut self,
        deck_id: Id,
        settings: &DeckSettings,
    ) -> Result<(), StoreError> {
        if !valid_retention(settings.desired_retention)
            || settings.learning_steps.is_empty()
            || settings.relearning_steps.is_empty()
            || !valid_steps(&settings.learning_steps)
            || !valid_steps(&settings.relearning_steps)
            || settings.new_per_day > 9999
            || settings.reviews_per_day > 9999
        {
            return Err(invalid("invalid deck settings"));
        }
        let decks = self.effective_decks()?;
        let Some(mut deck) = decks.into_iter().find(|deck| deck.id == deck_id)
        else {
            return Err(StoreError::NotFound(format!("deck {deck_id}")));
        };
        self.ensure_private_preset(&mut deck)?;
        let Some(mut preset) = self.preset(deck.preset_id)? else {
            return Err(StoreError::NotFound(format!(
                "preset {}",
                deck.preset_id
            )));
        };
        preset.new_per_day = settings.new_per_day;
        preset.reviews_per_day = settings.reviews_per_day;
        preset.learning_steps.clone_from(&settings.learning_steps);
        preset
            .relearning_steps
            .clone_from(&settings.relearning_steps);
        preset.desired_retention = settings.desired_retention;
        deck.overrides.new_limit = Some(settings.new_per_day);
        deck.overrides.review_limit = Some(settings.reviews_per_day);
        deck.overrides.desired_retention = Some(settings.desired_retention);
        self.write_preset(&preset)?;
        self.write_deck(&deck)?;
        Ok(())
    }

    fn reschedule_deck(
        &mut self,
        deck_id: Id,
        settings: &ranki_model::Settings,
    ) -> Result<usize, StoreError> {
        self.reschedule_deck_cards(deck_id, settings)
    }

    fn last_review_secs(&self, card_id: Id) -> Result<Option<i64>, StoreError> {
        self.conn
            .query_row(
                "SELECT MAX(id) FROM revlog WHERE cid = ?1 AND ease BETWEEN 1 AND 4 \
                 AND (type != 3 OR factor != 0)",
                [card_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .map(|stamp| stamp.map(|millis| millis.div_euclid(1_000)))
            .map_err(backend)
    }

    fn collection_created(&self) -> Result<i64, StoreError> {
        Self::collection_created(self)
    }

    fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Self::timing(self, now_secs)
    }

    fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        Self::learn_ahead_secs(self)
    }

    fn local_utc_offset(&self, now_secs: i64) -> Result<i32, StoreError> {
        Self::local_utc_offset(self, now_secs)
    }

    fn collection_modified(&self) -> Result<i64, StoreError> {
        Ok(read_stamps(&self.conn)?.modified)
    }
}

impl Collection {
    pub fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Ok(self.timing_full(now_secs)?.0)
    }

    pub fn timing_full(
        &self,
        now_secs: i64,
    ) -> Result<(Timing, TimingConfig), StoreError> {
        let modified = col_mod(&self.conn)?;
        self.timing_full_at(now_secs, modified)
    }

    pub(crate) fn timing_full_at(
        &self,
        now_secs: i64,
        modified: i64,
    ) -> Result<(Timing, TimingConfig), StoreError> {
        // Both caches key on col.mod, so another writer's rollover or offset change invalidates them here.
        let config = self.timing_config_at(modified)?;
        let cached = self.timing_now.get().into_iter().flatten().find_map(
            |(key, timing)| (key == (now_secs, modified)).then_some(timing),
        );
        if let Some(cached_timing) = cached {
            return Ok((cached_timing, config));
        }
        let created = self.collection_created()?;
        let timing = if config.scheduler_v1 {
            Timing::v1(now_secs, created)
        } else {
            let clock = SchedulerClock::from_offsets(
                config.creation_offset,
                anki::local_minutes_west(now_secs)?,
                config.rollover.or(Some(4)),
            );
            Timing::new(now_secs, created, clock)
        };
        let mut slots = self.timing_now.get();
        let target = slots
            .iter()
            .position(|entry| entry.is_none_or(|(key, _)| key.0 == now_secs))
            .unwrap_or(0);
        if let Some(slot) = slots.get_mut(target) {
            *slot = Some(((now_secs, modified), timing));
        }
        self.timing_now.set(slots);
        Ok((timing, config))
    }

    pub fn local_utc_offset(&self, now_secs: i64) -> Result<i32, StoreError> {
        Ok(anki::local_minutes_west(now_secs)?.saturating_mul(60))
    }

    pub fn write_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        if timing_config(&self.conn)?.scheduler_v1 {
            return Err(invalid(
                "rollover requires scheduler v2; upgrade the collection first",
            ));
        }
        let clamped = hour.min(23);
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = update_col(&transaction, false)?;
        ConfigEntry::synced("rollover", &json!(clamped)).write(&transaction)?;
        transaction.commit().map_err(backend)?;
        *self.timing_config.borrow_mut() = None;
        let _ = self.timing_now.take();
        Ok(())
    }

    fn timing_config_cached(&self) -> Result<TimingConfig, StoreError> {
        let modified = col_mod(&self.conn)?;
        self.timing_config_at(modified)
    }

    fn timing_config_at(
        &self,
        modified: i64,
    ) -> Result<TimingConfig, StoreError> {
        if let Some((cached_mod, config)) = self.timing_config.borrow().as_ref()
            && *cached_mod == modified
        {
            return Ok(*config);
        }
        let config = timing_config(&self.conn)?;
        *self.timing_config.borrow_mut() = Some((modified, config));
        Ok(config)
    }

    pub fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        self.timing_config_cached().map(|config| config.learn_ahead)
    }

    pub fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        self.timing_config_cached()
            .map(|config| config.load_balancer_enabled)
    }

    pub fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        self.timing_config_cached()
            .map(|config| config.fsrs_enabled)
    }

    pub fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
        let config = self.timing_config_cached()?;
        let mut warnings = Vec::new();
        if config.scheduler_v1 {
            warnings.push(
                "collection uses scheduler v1 and Ranki has no SM-2 scheduler. \
                 Cards are scheduled with FSRS."
                    .to_owned(),
            );
        }
        if !config.fsrs_enabled {
            warnings.push(
                "collection has FSRS disabled and Ranki has no SM-2 scheduler. \
                 Cards are scheduled with FSRS and auto optimization is skipped."
                    .to_owned(),
            );
        }
        Ok(warnings)
    }

    pub fn collection_created(&self) -> Result<i64, StoreError> {
        if let Some(created) = self.created.get() {
            return Ok(*created);
        }
        let created = self
            .conn
            .query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
            .map_err(backend)?;
        let _ = self.created.set(created);
        Ok(created)
    }

    pub(crate) fn model_list(&self) -> Result<Vec<NoteModel>, StoreError> {
        let modified = col_mod(&self.conn)?;
        if let Some(cache) = self.model_cache.borrow().as_ref()
            && cache.modified == modified
        {
            return Ok(cache.models.clone());
        }
        let (version, stored_models): (i64, String) = self
            .conn
            .query_row("SELECT ver, models FROM col WHERE id = 1", [], |row| {
                Ok((row.get(0)?, records::text(row.get::<_, SqlValue>(1)?)))
            })
            .map_err(backend)?;
        let models = if version >= 18
            && records::table_exists(&self.conn, "notetypes")?
        {
            records::models_from_tables(&self.conn)?
        } else {
            records::models_from_json(&stored_models)?
        };
        *self.model_cache.borrow_mut() = Some(ModelListCache {
            modified,
            models: models.clone(),
        });
        Ok(models)
    }
}
