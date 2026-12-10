//! Merging an incoming Anki collection into the existing one.
#![expect(
    clippy::excessive_nesting,
    clippy::indexing_slicing,
    clippy::missing_const_for_fn,
    clippy::shadow_reuse,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::type_complexity,
    reason = "Anki's two collection layouts share one import pipeline"
)]

mod cards;
mod decks;
mod models;
mod notes;
mod ords;
mod source;
mod write;

use std::collections::BTreeMap;
use std::collections::HashSet;

use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::NoteModel;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::FormatError;
use crate::ImportCounts;
use crate::ImportOptions;
use crate::ImportReport;
use crate::UpdateCondition;
use crate::error::db_error;
use crate::media::MediaRename;
use crate::schema::current_time;
use crate::schema::ensure_standard_indexes;

use self::cards::merge_cards;
use self::cards::merge_revlog;
use self::decks::merge_decks;
use self::decks::merge_presets;
use self::models::merge_models;
use self::notes::FieldMap;
use self::notes::merge_notes;
use self::notes::rewrite_incoming_notes;
use self::source::read_col_meta;
use self::source::read_metadata;
use self::source::read_source_blobs;
use self::write::write_col_stamp;
use self::write::write_metadata;

const DAY_SECS: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Legacy,
    Normalized,
}

#[derive(Clone, Copy, Debug)]
struct ColMeta {
    crt: i64,
    usn: i32,
    layout: Layout,
}

#[derive(Debug, Default)]
struct Metadata {
    presets: Vec<DeckPreset>,
    decks: Vec<EffectiveDeck>,
    models: Vec<NoteModel>,
    model_mtimes: BTreeMap<i64, i64>,
    kind_blobs: BTreeMap<i64, Vec<u8>>,
    common_blobs: BTreeMap<i64, Vec<u8>>,
    preset_blobs: BTreeMap<i64, Vec<u8>>,
    template_blobs: BTreeMap<(i64, i64), Vec<u8>>,
}

#[derive(Debug, Default)]
struct SourceBlobs {
    template_blobs: BTreeMap<(i64, i64), Vec<u8>>,
}

#[derive(Default)]
struct MergeState {
    next_id: i64,
    used_ids: HashSet<i64>,
    usn: i32,
    now_secs: i64,
    source_day_delta: i64,
    source_today: i64,
    target_today: i64,
    options: ImportOptions,
    model_map: BTreeMap<i64, i64>,
    field_maps: BTreeMap<i64, FieldMap>,
    sort_fields: BTreeMap<i64, usize>,
    template_maps: BTreeMap<i64, BTreeMap<i64, i64>>,
    restricted_templates: HashSet<i64>,
    changed_presets: HashSet<i64>,
    changed_models: HashSet<i64>,

    parent_renames: BTreeMap<String, String>,
    cloze_models: HashSet<i64>,
    accepted_mtimes: BTreeMap<i64, i64>,
    deck_map: BTreeMap<i64, i64>,
    preset_map: BTreeMap<i64, i64>,
    note_map: BTreeMap<i64, Option<i64>>,
    card_map: BTreeMap<i64, Option<i64>>,
    note_model: BTreeMap<i64, i64>,
    kind_blobs_new: BTreeMap<i64, Vec<u8>>,
    template_blob_overrides: BTreeMap<(i64, i64), Vec<u8>>,
    used_revlog_ids: HashSet<i64>,
    report: ImportReport,
}

struct NoteRow {
    id: i64,
    guid: String,
    mid: i64,
    modified: i64,
    tags: String,
    fields: String,
    sort_field: String,
    checksum: i64,
    flags: i32,
    data: String,
}

struct CardRow {
    id: i64,
    note_id: i64,
    deck_id: i64,
    ordinal: i64,
    modified: i64,
    kind: i32,
    queue: i32,
    due: i64,
    interval: i32,
    factor: i32,
    reps: i32,
    lapses: i32,
    left: i32,
    original_due: i64,
    original_deck_id: i64,
    flags: i32,
    data: String,
}

struct RevlogRow {
    id: i64,
    card_id: i64,
    ease: i32,
    interval: i32,
    last_interval: i32,
    factor: i32,
    time_ms: i32,
    kind: i32,
}

/// Merge an attached package collection into the main collection.
pub fn merge_collection(
    connection: &mut Connection,
    renames: &[MediaRename],
    media_count: usize,
    options: ImportOptions,
) -> Result<ImportReport, FormatError> {
    let transaction = connection
        .transaction()
        .map_err(db_error("cannot start import transaction"))?;
    // The merge resolves notes, cards, and revlog in memory, so these
    // indexes only tax its inserts. They return before the commit below.
    // A small import keeps them: rebuilding indexes over the whole
    // destination costs more than the inserts they slow down.
    let incoming_notes: i64 = transaction
        .query_row("SELECT COUNT(*) FROM incoming.notes", [], |row| row.get(0))
        .map_err(db_error("cannot count package notes"))?;
    if incoming_notes > 1_000 {
        transaction
            .execute_batch(
                "DROP INDEX IF EXISTS ix_notes_csum; \
                 DROP INDEX IF EXISTS ix_notes_usn; \
                 DROP INDEX IF EXISTS ix_cards_sched; \
                 DROP INDEX IF EXISTS ix_notes_guid; \
                 DROP INDEX IF EXISTS ix_cards_nid; \
                 DROP INDEX IF EXISTS ix_revlog_cid; \
                 DROP INDEX IF EXISTS ix_cards_usn; \
                 DROP INDEX IF EXISTS ix_revlog_usn;",
            )
            .map_err(db_error("cannot drop import indexes"))?;
    }
    rewrite_incoming_notes(&transaction, renames)?;

    let destination = read_col_meta(&transaction, "main")?;
    let incoming = read_col_meta(&transaction, "incoming")?;
    let now_secs = current_time()?;
    let source_today = day_number(now_secs, incoming.crt)?;
    let target_today = day_number(now_secs, destination.crt)?;
    let source_day_delta = source_today
        .checked_sub(target_today)
        .ok_or_else(|| FormatError::new("invalid collection creation time"))?;
    let target_usn = destination
        .usn
        .checked_add(1)
        .ok_or_else(|| FormatError::new("collection update number overflow"))?;
    let incoming_layout = incoming.layout;
    let mut target_metadata = read_metadata(&transaction, "main", destination)?;
    let source_metadata = read_metadata(&transaction, "incoming", incoming)?;
    let source_blobs = read_source_blobs(&transaction, incoming_layout)?;
    let mut state = MergeState::new(
        &transaction,
        &target_metadata,
        target_usn,
        now_secs,
        source_day_delta,
        source_today,
        target_today,
        options,
    )?;
    state.report.media = media_count;
    state.preset_map = merge_presets(
        &mut target_metadata.presets,
        &source_metadata.presets,
        &mut state,
    )?;
    for (old_id, new_id) in &state.preset_map {
        if old_id != new_id
            && state.changed_presets.contains(new_id)
            && let Some(blob) = source_metadata.preset_blobs.get(old_id)
        {
            let _ = target_metadata.preset_blobs.insert(*new_id, blob.clone());
        }
    }
    state.deck_map =
        merge_decks(&mut target_metadata, &source_metadata, &mut state)?;
    state.model_map = merge_models(
        &mut target_metadata.models,
        &source_metadata.models,
        &target_metadata.model_mtimes,
        &state.deck_map.clone(),
        &source_blobs,
        &mut state,
    )?;
    for ((ntid, ord), blob) in &state.template_blob_overrides {
        let _ = target_metadata
            .template_blobs
            .insert((*ntid, *ord), blob.clone());
    }

    merge_notes(&transaction, &mut state)?;
    merge_cards(&transaction, &mut state)?;
    merge_revlog(&transaction, &mut state)?;
    write_metadata(&transaction, &target_metadata, &state)?;
    write_col_stamp(&transaction, &state)?;
    ensure_standard_indexes(&transaction)?;

    transaction
        .commit()
        .map_err(db_error("cannot commit imported collection"))?;
    Ok(state.report)
}

fn day_number(now_secs: i64, crt: i64) -> Result<i64, FormatError> {
    now_secs
        .checked_sub(crt)
        .map(|elapsed| elapsed.div_euclid(DAY_SECS))
        .ok_or_else(|| FormatError::new("invalid collection creation time"))
}

impl MergeState {
    #[expect(
        clippy::too_many_arguments,
        reason = "the import state is built once from the two collections"
    )]
    fn new(
        connection: &Connection,
        target: &Metadata,
        usn: i32,
        now_secs: i64,
        source_day_delta: i64,
        source_today: i64,
        target_today: i64,
        options: ImportOptions,
    ) -> Result<Self, FormatError> {
        let mut maximum = 0_i64;
        for table in [
            "notes",
            "cards",
            "revlog",
            "decks",
            "deck_config",
            "notetypes",
        ] {
            maximum = maximum.max(max_table_id(connection, "main", table)?);
            maximum = maximum.max(max_table_id(connection, "incoming", table)?);
        }
        for model in &target.models {
            maximum = maximum.max(model.id);
        }
        for preset in &target.presets {
            maximum = maximum.max(preset.id);
        }
        for deck in &target.decks {
            maximum = maximum.max(deck.id);
        }
        Ok(Self {
            next_id: maximum.checked_add(1).ok_or_else(|| {
                FormatError::new("identifier overflow while importing package")
            })?,
            usn,
            now_secs,
            source_day_delta,
            source_today,
            target_today,
            options,
            used_revlog_ids: if options.with_scheduling {
                all_ids(connection, "main", "revlog")?.into_iter().collect()
            } else {
                HashSet::new()
            },
            ..Self::default()
        })
    }

    fn take_id(&mut self) -> Result<i64, FormatError> {
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or_else(|| {
            FormatError::new("identifier overflow while importing package")
        })?;
        let _ = self.used_ids.insert(id);
        Ok(id)
    }

    fn bump(count: &mut usize) -> Result<(), FormatError> {
        ImportCounts::increment(count)
    }
}

fn claim_id(
    state: &mut MergeState,
    used: &mut HashSet<i64>,
    preferred: i64,
) -> Result<i64, FormatError> {
    if preferred > 0 && used.insert(preferred) {
        return Ok(preferred);
    }
    loop {
        let id = state.take_id()?;
        if used.insert(id) {
            return Ok(id);
        }
    }
}

fn max_table_id(
    connection: &Connection,
    prefix: &str,
    table: &str,
) -> Result<i64, FormatError> {
    if !has_table(connection, prefix, table)? {
        return Ok(0);
    }
    let sql = format!("SELECT MAX(id) FROM {prefix}.{table}");
    let maximum: Option<i64> = connection
        .query_row(&sql, [], |row| row.get(0))
        .map_err(db_error(format!(
            "cannot read identifiers from {prefix}.{table}"
        )))?;
    Ok(maximum.unwrap_or_default())
}

fn all_ids(
    connection: &Connection,
    prefix: &str,
    table: &str,
) -> Result<Vec<i64>, FormatError> {
    if !has_table(connection, prefix, table)? {
        return Ok(Vec::new());
    }
    let sql = format!("SELECT id FROM {prefix}.{table}");
    let mut statement = connection.prepare(&sql).map_err(db_error(format!(
        "cannot read identifiers from {prefix}.{table}"
    )))?;
    let rows = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(db_error(format!(
            "cannot read identifiers from {prefix}.{table}"
        )))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error(format!(
            "cannot read identifiers from {prefix}.{table}"
        )))?;
    Ok(rows)
}

fn has_table(
    connection: &Connection,
    prefix: &str,
    table: &str,
) -> Result<bool, FormatError> {
    let sql = format!(
        "SELECT 1 FROM {prefix}.sqlite_master WHERE type = 'table' AND name = ?1"
    );
    connection
        .query_row(&sql, [table], |_| Ok(()))
        .optional()
        .map(|row| row.is_some())
        .map_err(db_error(format!("cannot inspect {prefix} schema")))
}

fn should_update(
    condition: UpdateCondition,
    existing: i64,
    incoming: i64,
) -> bool {
    match condition {
        UpdateCondition::IfNewer => existing < incoming,
        UpdateCondition::Always => true,
        UpdateCondition::Never => false,
    }
}

fn raw_stamps(raw: Option<&str>) -> (Option<i64>, i64) {
    let Some(value) =
        raw.and_then(|text| serde_json::from_str::<Value>(text).ok())
    else {
        return (None, 0);
    };
    let original = value
        .get("originalId")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0);
    let mtime = value.get("mod").and_then(Value::as_i64).unwrap_or_default();
    (original, mtime)
}

fn text_value(value: SqlValue) -> String {
    match value {
        SqlValue::Text(text) => text,
        SqlValue::Blob(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        SqlValue::Integer(number) => number.to_string(),
        SqlValue::Real(number) => number.to_string(),
        SqlValue::Null => String::new(),
    }
}
