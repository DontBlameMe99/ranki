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
//! - `is:new`, `is:learn`, `is:review`, `is:suspended`, `is:buried`.
//! - Plain words match note fields. `*` matches any number of characters.
//! - Quoted text keeps spaces inside one term; terms are combined with AND.
//!
//! All values are bound as SQL parameters.

mod anki;
mod answers;
mod col;
mod conn;
mod decks;
mod entities;
mod ids;
mod notes;
mod options;
mod queue;
mod records;
mod reopening;
mod scheduling;
mod schema;
mod search;
mod store;
mod tags;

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
    checksum, csum_value, html_to_text_line, legacy_checksum,
    legacy_field_text, sort_field, sort_field_with, strip_html,
    strip_html_preserving_media_filenames,
};
pub use col::upgrade_scheduler_v2;
pub use conn::register_collations;
pub use ids::insert_model_tables_for_import;
pub use options::{
    deck_from_json, deck_from_proto, deck_to_json, deck_to_proto,
    preset_from_json, preset_from_proto, preset_to_json, preset_to_proto,
};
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

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::path::Path;
use std::path::PathBuf;
use std::str;

use ranki_model::AppliedReview;
use ranki_model::Card;
use ranki_model::CardQueue;
use ranki_model::CardType;
use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::Note;
use ranki_model::NoteModel;
use ranki_model::RevLog;
use ranki_model::ReviewDecision;
use ranki_model::StockModelKind;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OpenFlags;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;

use answers::adjust_deck_counts;
use answers::card_revision;
use answers::write_card;
use answers::write_card_row;
use answers::write_review;
use col::col_mod;
use col::conf_text;
use col::ensure_due_indexes;
use col::next_stamp;
use col::update_col;
use conn::configure_connection;
use conn::register_functions;
use decks::deck_list_from;
use ids::fresh_model_id;
use ids::insert_model_tables;
use ids::models_in_tables;
use ids::models_json_installing;
use notes::normalize_note_text;

pub const SEARCH_SYNTAX: &str = "deck:, tag:, note:, is:new/learn/review/due/suspended/buried, plain field text, * wildcard";
const HOME_DECK_SQL: &str = "CASE WHEN c.odid != 0 THEN c.odid ELSE c.did END";
const TRUE_DUE_SQL: &str = "CASE WHEN c.odid != 0 THEN c.odue ELSE c.due END";

pub(crate) const fn home_deck(deck_id: Id, original_deck_id: Id) -> Id {
    if original_deck_id == 0 {
        deck_id
    } else {
        original_deck_id
    }
}

/// An Anki collection backed by a SQLite file.
pub struct Collection {
    conn: Connection,
    path: PathBuf,
    created: OnceCell<i64>,
    timing_config: OnceCell<TimingConfig>,
    timing_now: Cell<Option<(i64, Timing)>>,
    options_cache: RefCell<Option<OptionsCache>>,
    preset_cache: RefCell<Option<PresetCache>>,
    tags_cache: RefCell<Option<TagsCache>>,
}

#[derive(Clone, Copy)]
struct TimingConfig {
    creation_offset: Option<i32>,
    rollover: Option<u8>,
    scheduler_v1: bool,
}

struct OptionsCache {
    modified: i64,
    decks: Vec<EffectiveDeck>,
}

struct PresetCache {
    modified: i64,
    presets: Vec<DeckPreset>,
}

struct TagsCache {
    modified: i64,
    registry: Vec<String>,
    tags: Vec<String>,
}

type QueueOptions = (Vec<EffectiveDeck>, Vec<DeckPreset>);

struct DeckFilter {
    params: Vec<SqlValue>,
    missing: bool,
}

fn timing_config_from_conf(conf: &str) -> TimingConfig {
    let object: Json = serde_json::from_str(conf).unwrap_or(Json::Null);
    timing_config_from_json(&object)
}

fn timing_config_from_json(object: &Json) -> TimingConfig {
    let creation_offset = object
        .get("creationOffset")
        .and_then(Json::as_i64)
        .and_then(|value| i32::try_from(value).ok());
    let rollover = object
        .get("rollover")
        .and_then(Json::as_u64)
        .and_then(|value| u8::try_from(value).ok());
    let scheduler_v1 = object
        .get("schedVer")
        .and_then(Json::as_i64)
        .is_none_or(|version| version < 2);
    TimingConfig {
        creation_offset,
        rollover,
        scheduler_v1,
    }
}

fn timing_config(conn: &Connection) -> Result<TimingConfig, StoreError> {
    if records::table_exists(conn, "config")? {
        let value = |key: &str| -> Result<Option<Json>, StoreError> {
            let stored: Option<SqlValue> = conn
                .query_row(
                    "SELECT val FROM config WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(backend)?;
            Ok(match stored {
                Some(SqlValue::Blob(bytes)) => {
                    serde_json::from_slice(&bytes).ok()
                }
                Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
                Some(SqlValue::Integer(number)) => Some(Json::from(number)),
                _ => None,
            })
        };
        return Ok(TimingConfig {
            creation_offset: value("creationOffset")?
                .and_then(|json| json.as_i64())
                .and_then(|number| i32::try_from(number).ok()),
            rollover: value("rollover")?
                .and_then(|json| json.as_u64())
                .and_then(|number| u8::try_from(number).ok()),
            scheduler_v1: value("schedVer")?
                .and_then(|json| json.as_i64())
                .is_none_or(|version| version < 2),
        });
    }
    Ok(timing_config_from_conf(&conf_text(conn)?))
}

impl Collection {
    /// Creates a new Anki collection at `path`.
    ///
    /// # Errors
    ///
    /// Returns an error when the file already exists or SQLite cannot create
    /// the schema and the default collection row.
    pub fn create(path: &Path) -> Result<Self, StoreError> {
        if path.exists() {
            return Err(StoreError::InvalidData(format!(
                "collection already exists: {}",
                path.display()
            )));
        }
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(backend)?;
        register_collations(&conn)?;
        register_functions(&conn)?;
        configure_connection(&conn)?;
        let transaction = conn.transaction().map_err(backend)?;
        for statement in schema::CREATE_STATEMENTS {
            transaction.execute(statement, []).map_err(backend)?;
        }
        let now_secs = anki::now_secs()?;
        let creation_offset = anki::local_minutes_west(now_secs)?;
        let col = schema::default_col(
            now_secs,
            anki::now_ms()?,
            Some(creation_offset),
        );
        let text = |key: &str| -> Result<String, StoreError> {
            let value =
                col.get(key).ok_or_else(|| invalid("missing col field"))?;
            serde_json::to_string(value)
                .map_err(|error| invalid(error.to_string()))
        };
        transaction
            .execute(
                "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, \
                 tags) VALUES (1, ?1, ?2, ?3, ?4, 0, 0, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    col.get("crt").and_then(Json::as_i64).unwrap_or(now_secs),
                    col.get("mod").and_then(Json::as_i64).unwrap_or_default(),
                    col.get("scm").and_then(Json::as_i64).unwrap_or_default(),
                    col.get("ver").and_then(Json::as_i64).unwrap_or_default(),
                    col.get("ls").and_then(Json::as_i64).unwrap_or_default(),
                    text("conf")?,
                    text("models")?,
                    text("decks")?,
                    text("dconf")?,
                    text("tags")?,
                ],
            )
            .map_err(backend)?;
        transaction.commit().map_err(backend)?;
        Self::open(path)
    }

    /// Opens an existing collection for reading and writing.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is missing, locked, or has no `col`
    /// table.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .map_err(backend)?;
        register_collations(&conn)?;
        register_functions(&conn)?;
        configure_connection(&conn)?;
        if !records::table_exists(&conn, "col")? {
            return Err(invalid("not an Anki collection"));
        }
        let _ = upgrade_scheduler_v2(&mut conn)?;
        ensure_due_indexes(&conn)?;
        Ok(Self {
            conn,
            path: path.to_path_buf(),
            created: OnceCell::new(),
            timing_config: OnceCell::new(),
            timing_now: Cell::new(None),
            options_cache: RefCell::new(None),
            preset_cache: RefCell::new(None),
            tags_cache: RefCell::new(None),
        })
    }

    /// Returns the collection's file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads all deck presets from the active storage layout.
    ///
    /// Values come from the cache keyed by `col.mod`.
    ///
    /// # Errors
    /// Returns an error when collection metadata cannot be read.
    pub fn presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
        self.cached_presets(col_mod(&self.conn)?)
    }

    /// Reads one deck preset by id.
    ///
    /// # Errors
    /// Returns an error when collection metadata cannot be read.
    pub fn preset(&self, id: Id) -> Result<Option<DeckPreset>, StoreError> {
        Ok(self.presets()?.into_iter().find(|preset| preset.id == id))
    }

    /// Reads deck identity and overrides from the active storage layout.
    ///
    /// Values come from the cache keyed by `col.mod`.
    ///
    /// # Errors
    /// Returns an error when collection metadata cannot be read.
    pub fn effective_decks(&self) -> Result<Vec<EffectiveDeck>, StoreError> {
        Ok(self.queue_options()?.0)
    }

    /// Reads the deck and preset state used by the queue builder.
    ///
    /// The cache follows `col.mod`, so local writes and external commits both
    /// invalidate it. Presets use their own cache so unreadable decks do not
    /// affect preset reads.
    pub(crate) fn queue_options(&self) -> Result<QueueOptions, StoreError> {
        let modified = col_mod(&self.conn)?;
        if self
            .options_cache
            .borrow()
            .as_ref()
            .is_some_and(|cache| cache.modified == modified)
        {
            let borrowed = self.options_cache.borrow();
            let Some(cached) = borrowed.as_ref() else {
                return Err(invalid("options cache disappeared"));
            };
            let presets = self.cached_presets(modified).unwrap_or_default();
            return Ok((cached.decks.clone(), presets));
        }
        let decks = options::effective_decks(&self.conn)?;
        let presets = self.cached_presets(modified).unwrap_or_default();
        let _ = self.options_cache.borrow_mut().replace(OptionsCache {
            modified,
            decks: decks.clone(),
        });
        Ok((decks, presets))
    }

    fn cached_presets(
        &self,
        modified: i64,
    ) -> Result<Vec<DeckPreset>, StoreError> {
        if self
            .preset_cache
            .borrow()
            .as_ref()
            .is_some_and(|cache| cache.modified == modified)
        {
            let borrowed = self.preset_cache.borrow();
            let Some(cached) = borrowed.as_ref() else {
                return Err(invalid("preset cache disappeared"));
            };
            return Ok(cached.presets.clone());
        }
        let presets = options::presets(&self.conn)?;
        let _ = self.preset_cache.borrow_mut().replace(PresetCache {
            modified,
            presets: presets.clone(),
        });
        Ok(presets)
    }

    /// Writes one preset back to the active storage layout.
    ///
    /// # Errors
    /// Returns an error when the preset cannot be written.
    pub fn write_preset(&self, preset: &DeckPreset) -> Result<(), StoreError> {
        options::write_preset(&self.conn, preset)
    }

    /// Writes one deck back to the active storage layout.
    ///
    /// # Errors
    /// Returns an error when the deck cannot be written.
    pub fn write_deck(&self, deck: &EffectiveDeck) -> Result<(), StoreError> {
        options::write_deck(&self.conn, deck)
    }

    /// Installs a stock note type and returns the stored model.
    ///
    /// The existing model is returned when the collection already has that
    /// stock type. Schema-18 collections that keep note types in normalized
    /// tables get rows there instead of `col.models`.
    fn install_model(
        &mut self,
        kind: StockModelKind,
    ) -> Result<NoteModel, StoreError> {
        let existing = self.model_list()?;
        if let Some(model) = existing
            .iter()
            .find(|model| StockModelKind::of(model) == Some(kind))
        {
            return Ok(model.clone());
        }
        let mut model = kind.definition();
        model.id = fresh_model_id(&self.conn, &existing)?;
        let col = records::read_col(&self.conn)?;
        let stamp = col_stamp(&col)?;
        let tables = models_in_tables(&self.conn, &col)?;
        let models = if tables {
            None
        } else {
            Some(models_json_installing(&col.models, &model)?)
        };
        let transaction = self.conn.transaction().map_err(backend)?;
        if let Some(json) = models.as_deref() {
            transaction
                .execute(
"UPDATE col SET mod = ?1, scm = ?2, models = ?3 WHERE id = 1",
params![stamp.modified, stamp.scm, json],
                )
                .map_err(backend)?;
        } else {
            transaction
                .execute(
                    "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
                    params![stamp.modified, stamp.scm],
                )
                .map_err(backend)?;
            insert_model_tables(&transaction, &model, &stamp)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(model)
    }

    /// Returns the collection creation time in Unix seconds.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be read.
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

    /// Returns Anki's day boundary for `now_secs`.
    ///
    /// # Errors
    /// Returns an error when the collection metadata cannot be read.
    pub fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        if let Some((cached_now, cached)) = self.timing_now.get().as_ref()
            && *cached_now == now_secs
        {
            return Ok(*cached);
        }
        let config = if let Some(config) = self.timing_config.get() {
            *config
        } else {
            let config = timing_config(&self.conn)?;
            let _ = self.timing_config.set(config);
            config
        };
        let created = self.collection_created()?;
        let timing = if config.scheduler_v1 {
            Timing::v1(now_secs, created)
        } else {
            Timing::new(
                now_secs,
                created,
                config.creation_offset,
                anki::local_minutes_west(now_secs)?,
                config.rollover.or(Some(4)),
            )
        };
        self.timing_now.set(Some((now_secs, timing)));
        Ok(timing)
    }

    /// Sets the local hour when Anki starts a new day.
    ///
    /// # Errors
    /// Returns an error when the collection config cannot be written.
    pub fn write_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        if timing_config(&self.conn)?.scheduler_v1 {
            return Err(invalid(
                "rollover requires scheduler v2; upgrade the collection first",
            ));
        }
        let clamped = hour.min(23);
        let transaction = self.conn.transaction().map_err(backend)?;
        let _ = update_col(&transaction, false)?;
        if records::table_exists(&transaction, "config")? {
            transaction
                .execute(
                    "INSERT INTO config (key, usn, mtime_secs, val) \
                     VALUES ('rollover', -1, ?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
                     mtime_secs = excluded.mtime_secs, usn = excluded.usn",
                    params![
                        anki::now_secs()?,
                        json!(clamped).to_string().into_bytes()
                    ],
                )
                .map_err(backend)?;
        } else {
            let col = records::read_col(&transaction)?;
            let mut config = parse_conf(&col.conf)?;
            let object = config
                .as_object_mut()
                .ok_or_else(|| invalid("conf is not an object"))?;
            let _ = object.insert(String::from("rollover"), json!(clamped));
            let text = serde_json::to_string(&config).map_err(backend)?;
            transaction
                .execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
                .map_err(backend)?;
        }
        transaction.commit().map_err(backend)?;
        let _ = self.timing_config.take();
        let _ = self.timing_now.take();
        Ok(())
    }

    /// Returns Anki's learn-ahead window in seconds, from `collapseTime`.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection config cannot be read.
    pub fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        queue::learn_ahead_secs(&self.conn)
    }

    /// Runs the scheduler-v1 upgrade on this collection.
    ///
    /// # Errors
    /// Returns an error when the collection cannot be written.
    pub fn upgrade_scheduler_v2(&mut self) -> Result<bool, StoreError> {
        let upgraded = upgrade_scheduler_v2(&mut self.conn)?;
        let _ = self.timing_config.take();
        let _ = self.timing_now.take();
        Ok(upgraded)
    }

    /// Checkpoints the write-ahead log, if the collection uses one.
    ///
    /// # Errors
    ///
    /// Returns an error when SQLite cannot report or checkpoint the journal.
    pub fn checkpoint(&self) -> Result<(), StoreError> {
        let mode: String = self
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .map_err(backend)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Ok(());
        }
        let busy: i64 = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .map_err(backend)?;
        if busy != 0 {
            return Err(invalid("checkpoint blocked by another writer"));
        }
        Ok(())
    }

    /// Checkpoints and closes the collection.
    ///
    /// # Errors
    ///
    /// Returns an error when the checkpoint or the SQLite close fails.
    pub fn close(self) -> Result<(), StoreError> {
        self.checkpoint()?;
        let Self { conn, .. } = self;
        conn.close().map_err(|(_, error)| backend(error))
    }

    /// Returns a single review log entry by id.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be read.
    pub fn revlog(&self, id: Id) -> Result<Option<RevLog>, StoreError> {
        self.conn
            .query_row(
                "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type FROM revlog WHERE id = \
                 ?1",
                [id],
                records::revlog_from_row,
            )
            .optional()
            .map_err(backend)
    }

    /// Persists several scheduled reviews and their log entries in one
    /// transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when any card does not exist or the write fails. A
    /// failed batch writes nothing.
    pub fn apply_reviews(
        &mut self,
        decisions: &[ReviewDecision],
    ) -> Result<(), StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let transaction = self.conn.transaction().map_err(backend)?;
        let usn = update_col(&transaction, false)?;
        for decision in decisions {
            write_review(&transaction, usn, decision, today, true)?;
        }
        transaction.commit().map_err(backend)?;
        Ok(())
    }

    fn apply_review_with_leech(
        &mut self,
        decision: &ReviewDecision,
        leech_enabled: bool,
    ) -> Result<AppliedReview, StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let transaction = self.conn.transaction().map_err(backend)?;
        let current = card_revision(&transaction, decision.card.id)?;
        if current != Some((decision.expected_modified, decision.expected_usn))
        {
            return Err(invalid("card changed since it was loaded"));
        }
        let usn = update_col(&transaction, false)?;
        let applied =
            write_review(&transaction, usn, decision, today, leech_enabled)?;
        transaction.commit().map_err(backend)?;
        Ok(applied)
    }

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "undo restores the card, note tag, buried siblings and counters in one transaction"
    )]
    fn undo_review_impl(
        &mut self,
        before: &Card,
        revlog_id: Id,
        answer_day: Option<u32>,
        leech_tag_added: bool,
    ) -> Result<bool, StoreError> {
        let today = self.timing(anki::now_secs()?)?.days_elapsed;
        let answer_millis: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM revlog WHERE id = ?1 AND cid = ?2 AND id = \
                 (SELECT MAX(id) FROM revlog WHERE cid = ?2)",
                params![revlog_id, before.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let Some(millis) = answer_millis else {
            return Ok(false);
        };
        let charged_day = match answer_day {
            Some(day) => day,
            None => self.timing(millis.div_euclid(1_000))?.days_elapsed,
        };
        let transaction = self.conn.transaction().map_err(backend)?;
        let usn = update_col(&transaction, false)?;
        transaction
            .execute(
                "DELETE FROM revlog WHERE id = ?1 AND cid = ?2",
                params![revlog_id, before.id],
            )
            .map_err(backend)?;
        write_card_row(&transaction, before, before.modified, usn)?;
        let mut statement = transaction
            .prepare(
                "SELECT id, type, due FROM cards WHERE nid = ?1 AND queue = -2 AND id != ?2 AND mod = ?3",
            )
            .map_err(backend)?;
        let rows = statement
            .query_map(
                params![before.note_id, before.id, millis.div_euclid(1_000)],
                |row| {
                    Ok((
                        row.get::<_, Id>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .map_err(backend)?;
        let mut siblings = Vec::new();
        for row in rows {
            let (id, card_type, due) = row.map_err(backend)?;
            siblings.push((
                id,
                queue::restore_queue(CardType::from_code(card_type), due),
            ));
        }
        drop(statement);
        for (id, queue) in siblings {
            transaction
                .execute(
                    "UPDATE cards SET queue = ?1 WHERE id = ?2",
                    params![queue, id],
                )
                .map_err(backend)?;
        }
        let home = home_deck(before.deck_id, before.original_deck_id);
        let (new_delta, review_delta) = match before.queue {
            CardQueue::New => (-1_i64, 0_i64),
            CardQueue::Review | CardQueue::DayLearning => (0, -1),
            CardQueue::Learning
            | CardQueue::Suspended
            | CardQueue::Buried
            | CardQueue::ManuallyBuried
            | CardQueue::Preview => (0, 0),
        };
        if charged_day == today {
            adjust_deck_counts(
                &transaction,
                home,
                today,
                new_delta,
                review_delta,
            )?;
        }
        if leech_tag_added {
            let stored: Option<(String, i64)> = transaction
                .query_row(
                    "SELECT tags, mod FROM notes WHERE id = ?1",
                    [before.note_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(backend)?;
            if let Some((stored_tags, stored_modified)) = stored {
                let mut tags = anki::decode_tags(&stored_tags);
                if let Some(position) = tags
                    .iter()
                    .position(|tag| tag.eq_ignore_ascii_case("leech"))
                {
                    let _ = tags.remove(position);
                    let canonified = tags::canonify(&tags, &transaction, usn)?;
                    let modified = next_stamp(stored_modified, anki::now_ms()?);
                    transaction
                        .execute(
                            "UPDATE notes SET tags = ?1, mod = ?2, usn = ?3 WHERE id = ?4",
                            params![
                                anki::encode_tags(&canonified),
                                modified,
                                usn,
                                before.note_id,
                            ],
                        )
                        .map_err(backend)?;
                }
            }
        }
        transaction.commit().map_err(backend)?;
        Ok(true)
    }

    /// Lists every deck, including an empty Default deck.
    ///
    /// # Errors
    /// Returns an error when the collection cannot be read.
    pub fn deck_list(&self) -> Result<Vec<Deck>, StoreError> {
        deck_list_from(&self.conn)
    }

    fn model_list(&self) -> Result<Vec<NoteModel>, StoreError> {
        let col = records::read_col(&self.conn)?;
        if models_in_tables(&self.conn, &col)? {
            return records::models_from_tables(&self.conn);
        }
        records::models_from_json(&col.models)
    }

    /// Lists the deck and every subdeck below it in the `A::B` hierarchy.
    /// Returns an empty list when the deck is missing.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    pub fn deck_subtree(&self, deck_id: Id) -> Result<Vec<Id>, StoreError> {
        let decks = self.deck_list()?;
        let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
            return Ok(Vec::new());
        };
        Ok(deck_subtree_ids(&decks, &deck.name))
    }

    fn deck_filter(
        &self,
        deck_id: Option<Id>,
    ) -> Result<DeckFilter, StoreError> {
        let Some(id) = deck_id else {
            return Ok(DeckFilter {
                params: Vec::new(),
                missing: false,
            });
        };
        let ids = self.deck_subtree(id)?;
        if ids.is_empty() {
            return Ok(DeckFilter {
                params: Vec::new(),
                missing: true,
            });
        }
        Ok(DeckFilter {
            params: ids.into_iter().map(SqlValue::Integer).collect(),
            missing: false,
        })
    }

    /// Builds a search query with the current day and learn-ahead cutoff.
    fn search_query_timed(
        &self,
        query: &str,
    ) -> Result<search::SearchQuery, StoreError> {
        let tokens = search::tokenize(query)?;
        let decks = if search::needs_decks(&tokens) {
            self.deck_list()?
        } else {
            Vec::new()
        };
        let models = if search::needs_models(&tokens) {
            self.model_list()?
        } else {
            Vec::new()
        };
        let (today, learn_cutoff) = if search::needs_timing(&tokens) {
            let now = anki::now_secs()?;
            let timing = self.timing(now)?;
            (
                i64::from(timing.days_elapsed),
                now.saturating_add(queue::learn_ahead_secs(&self.conn)?),
            )
        } else {
            (0, 0)
        };
        search::build(&tokens, &decks, &models, today, learn_cutoff)
    }

    /// Chooses the smallest source that satisfies a card-id search.
    fn card_source(
        &self,
        search: &search::SearchQuery,
    ) -> Result<&'static str, StoreError> {
        match search.source {
            search::SearchSource::Notes => {
                Ok("cards c JOIN notes n ON n.id = c.nid")
            }
            search::SearchSource::Deck if self.deck_is_broad(search)? => {
                Ok("cards c NOT INDEXED")
            }
            search::SearchSource::Deck | search::SearchSource::Cards => {
                Ok("cards c")
            }
        }
    }

    /// A broad deck filter is cheaper as a rowid scan than as an index lookup
    /// followed by a sort. Counts are exact and use the deck index.
    fn deck_is_broad(
        &self,
        search: &search::SearchQuery,
    ) -> Result<bool, StoreError> {
        let total = self
            .conn
            .query_row("SELECT COUNT(*) FROM cards", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(backend)?;
        if total == 0 {
            return Ok(false);
        }
        let sql =
            format!("SELECT COUNT(*) FROM cards c WHERE {}", search.clause);
        let matched = self
            .conn
            .query_row(&sql, params_from_iter(search.params.clone()), |row| {
                row.get::<_, i64>(0)
            })
            .map_err(backend)?;
        Ok(matched.saturating_mul(2) >= total)
    }

    /// Returns up to `limit` matching card ids starting at `offset`.
    ///
    /// # Errors
    /// Returns an error when the query is invalid, a page bound is too large,
    /// or the database cannot be read.
    #[expect(
        clippy::too_many_arguments,
        reason = "page bounds stay explicit at the call site"
    )]
    pub fn find_cards_page(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Id>, StoreError> {
        let limit_value =
            i64::try_from(limit).map_err(|_| invalid("limit too large"))?;
        let offset_value =
            i64::try_from(offset).map_err(|_| invalid("offset too large"))?;
        let search = self.search_query_timed(query)?;
        let source = self.card_source(&search)?;
        let sql = format!(
            "SELECT c.id FROM {source} WHERE {} ORDER BY c.id LIMIT ? OFFSET ?",
            search.clause
        );
        let mut parameters = search.params;
        parameters.push(SqlValue::Integer(limit_value));
        parameters.push(SqlValue::Integer(offset_value));
        let mut statement = self.conn.prepare(&sql).map_err(backend)?;
        let rows = statement
            .query_map(params_from_iter(parameters), |row| row.get::<_, Id>(0))
            .map_err(backend)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(backend)?);
        }
        Ok(ids)
    }
    /// Returns the deck of the first card for a note, if it has one.
    ///
    /// # Errors
    /// Returns an error when the database cannot be read.
    pub fn note_deck_id(&self, note_id: Id) -> Result<Option<Id>, StoreError> {
        self.conn
            .query_row(
                "SELECT did FROM cards WHERE nid = ?1 LIMIT 1",
                [note_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)
    }

    /// Replaces a note's fields, tags, and note type.
    ///
    /// Cards move only when `deck_id` is set. `expected_modified` rejects the
    /// write inside the transaction when another writer changed the note.
    ///
    /// # Errors
    /// Returns an error when the note or model is missing, the field count does
    /// not match the model, the edit would change the card set, a supplied
    /// revision is stale, or the write fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "the revision and deck move are independent write guards"
    )]
    pub fn update_note_checked(
        &mut self,
        note: &Note,
        deck_id: Option<Id>,
        expected_modified: Option<i64>,
    ) -> Result<(), StoreError> {
        self.write_note(note, deck_id, expected_modified)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "note updates keep validation and writes in one transaction"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the revision and deck move are independent write guards"
    )]
    fn write_note(
        &mut self,
        note: &Note,
        deck_id: Option<Id>,
        expected_modified: Option<i64>,
    ) -> Result<(), StoreError> {
        let model = self
            .model_list()?
            .into_iter()
            .find(|model| model.id == note.model_id)
            .ok_or_else(|| {
                StoreError::NotFound(format!("model {}", note.model_id))
            })?;
        if note.fields.is_empty() || note.fields.len() != model.fields.len() {
            return Err(invalid("field count does not match model"));
        }
        if let Some(target) = deck_id
            && !self.deck_subtree(target)?.contains(&target)
        {
            return Err(StoreError::NotFound(format!("deck {target}")));
        }
        let normalize_text = normalize_note_text(&self.conn)?;
        let mut fields = note.fields.clone();
        for field in &mut fields {
            anki::normalize_field(field, normalize_text);
        }
        let first = fields.first().map_or("", String::as_str);
        let transaction = self.conn.transaction().map_err(backend)?;
        let stored_modified: Option<i64> = transaction
            .query_row(
                "SELECT mod FROM notes WHERE id = ?1",
                [note.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let Some(current_modified) = stored_modified else {
            return Err(StoreError::NotFound(format!("note {}", note.id)));
        };
        if expected_modified
            .is_some_and(|expected| expected != current_modified)
        {
            return Err(invalid("note changed; read it again"));
        }
        let mut expected = model.card_ordinals(&fields);
        expected.sort_unstable();
        let mut statement = transaction
            .prepare("SELECT ord FROM cards WHERE nid = ?1 ORDER BY ord")
            .map_err(backend)?;
        let rows = statement
            .query_map([note.id], |row| row.get::<_, i64>(0))
            .map_err(backend)?;
        let mut stored = Vec::new();
        for row in rows {
            stored.push(
                u16::try_from(row.map_err(backend)?)
                    .map_err(|_| invalid("card ordinal out of range"))?,
            );
        }
        if !model.is_cloze()
            && expected.iter().all(|ordinal| stored.contains(ordinal))
        {
            // Legacy rows for guarded templates stay valid during edits.
        } else if expected != stored {
            return Err(invalid("editing would change the card set"));
        }
        drop(statement);
        let usn = update_col(&transaction, false)?;
        let tags = tags::canonify(&note.tags, &transaction, usn)?;
        let modified =
            anki::now_secs()?.max(current_modified.saturating_add(1));
        let sort_field = anki::sort_field_with(
            &fields,
            usize::from(model.sort_field_index),
            normalize_text,
        );
        let checksum = anki::checksum_with(first, normalize_text);
        transaction
            .execute(
                "UPDATE notes SET mid = ?1, mod = ?2, usn = ?3, tags = ?4, flds = ?5, \
                 sfld = ?6, csum = ?7 WHERE id = ?8",
                params![
                    note.model_id,
                    modified,
                    usn,
                    anki::encode_tags(&tags),
                    anki::encode_fields(&fields),
                    sort_field,
                    anki::csum_value(checksum),
                    note.id,
                ],
            )
            .map_err(backend)?;
        if let Some(target) = deck_id {
            transaction
                .execute(
                    "UPDATE cards SET did = ?1, mod = ?2, usn = ?3 WHERE nid = ?4",
                    params![target, modified, usn, note.id],
                )
                .map_err(backend)?;
        }
        transaction.commit().map_err(backend)
    }

    /// Updates every card in one transaction. Each card uses a savepoint, so a
    /// failed stale or modification check keeps writes made for earlier cards
    /// and returns that error.
    ///
    /// # Errors
    ///
    /// Returns the first card error. Cards before it stay committed.
    pub fn update_cards(
        &mut self,
        cards: &[Card],
        now_secs: i64,
    ) -> Result<(), StoreError> {
        let mut transaction = self.conn.transaction().map_err(backend)?;
        for card in cards {
            let mut savepoint = transaction.savepoint().map_err(backend)?;
            match write_card(&savepoint, card, now_secs) {
                Ok(()) => savepoint.commit().map_err(backend)?,
                Err(error) => {
                    savepoint.rollback().map_err(backend)?;
                    savepoint.finish().map_err(backend)?;
                    transaction.commit().map_err(backend)?;
                    return Err(error);
                }
            }
        }
        transaction.commit().map_err(backend)
    }
}

#[cfg(test)]
mod tests;
