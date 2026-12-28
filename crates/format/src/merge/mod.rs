mod cards;
mod decks;
mod fast;
mod models;
mod notes;
mod ords;
mod source;
mod write;

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::NoteModel;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use serde_json::Value;

use crate::FormatError;
use crate::ImportCounts;
use crate::ImportOptions;
use crate::ImportReport;
use crate::UpdateCondition;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;
use crate::media::MediaRename;
use crate::schema::current_time;
use crate::schema::ensure_standard_indexes;

use self::cards::merge_cards;
use self::cards::merge_revlog;
use self::decks::merge_decks;
use self::decks::merge_presets;
use self::fast::try_fast_copy;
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

#[derive(Clone, Copy, Debug)]
struct ImportClock {
    now_secs: i64,
    source_day_delta: i64,
    source_today: i64,
    target_today: i64,
}

impl ImportClock {
    fn between(
        now_secs: i64,
        destination: &ColMeta,
        incoming: &ColMeta,
    ) -> Result<Self, FormatError> {
        let source_today = day_number(now_secs, incoming.crt)?;
        let target_today = day_number(now_secs, destination.crt)?;
        let source_day_delta =
            source_today.checked_sub(target_today).ok_or_else(|| {
                FormatError::new("invalid collection creation time")
            })?;
        Ok(Self {
            now_secs,
            source_day_delta,
            source_today,
            target_today,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct MergeOptions {
    update_notes: UpdateCondition,
    update_notetypes: UpdateCondition,
    merge_notetypes: bool,
    with_scheduling: bool,
    with_deck_configs: bool,
}

#[derive(Clone, Copy)]
enum NoteCount {
    Empty,
    Conflicting,
    Duplicate,
    Updated,
    New,
}

#[derive(Clone, Copy)]
enum NotetypeCount {
    Conflicting,
    New,
    Updated,
    Duplicate,
}

#[derive(Clone, Copy)]
enum DeckCount {
    Updated,
    New,
}

#[derive(Clone, Copy)]
enum PresetCount {
    Duplicate,
    New,
}

#[derive(Clone, Copy, Debug)]
struct ImportSchedule {
    clock: ImportClock,
    usn: i32,
    options: MergeOptions,
}

type TemplateBlobMap = BTreeMap<(i64, i64), Vec<u8>>;

#[derive(Debug, Default)]
struct Metadata {
    presets: Vec<DeckPreset>,
    decks: Vec<EffectiveDeck>,
    models: Vec<NoteModel>,
    model_mtimes: BTreeMap<i64, i64>,
    kind_blobs: BTreeMap<i64, Vec<u8>>,
    common_blobs: BTreeMap<i64, Vec<u8>>,
    preset_blobs: BTreeMap<i64, Vec<u8>>,
    template_blobs: TemplateBlobMap,
}

struct ModelMapping {
    source_id: i64,
    field_map: FieldMap,
    sort_field: usize,
    templates: BTreeMap<i64, i64>,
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
    options: MergeOptions,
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
    note_map: HashMap<i64, Option<i64>>,
    card_map: HashMap<i64, Option<i64>>,
    note_model: HashMap<i64, i64>,
    kind_blobs_new: BTreeMap<i64, Vec<u8>>,
    template_blob_overrides: TemplateBlobMap,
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

pub struct ImportRequest<'a> {
    renames: &'a [MediaRename],
    media_count: usize,
    options: ImportOptions,
}

impl<'a> ImportRequest<'a> {
    #[must_use]
    pub const fn new(
        renames: &'a [MediaRename],
        media_count: usize,
        options: ImportOptions,
    ) -> Self {
        Self {
            renames,
            media_count,
            options,
        }
    }

    pub fn merge(
        self,
        connection: &mut Connection,
    ) -> Result<ImportReport, FormatError> {
        let transaction = connection
            .transaction()
            .map_err(db_error("cannot start import transaction"))?;
        prepare_import_indexes(&transaction)?;
        rewrite_incoming_notes(&transaction, self.renames)?;

        let destination = read_col_meta(&transaction, "main")?;
        let incoming = read_col_meta(&transaction, "incoming")?;
        let clock =
            ImportClock::between(current_time()?, &destination, &incoming)?;
        let target_usn = destination.usn.checked_add(1).ok_or_else(|| {
            FormatError::new("collection update number overflow")
        })?;
        let incoming_layout = incoming.layout;
        let mut target_metadata =
            read_metadata(&transaction, "main", destination)?;
        let mut source_metadata =
            read_metadata(&transaction, "incoming", incoming)?;
        source_metadata.template_blobs =
            read_source_blobs(&transaction, incoming_layout)?;
        let options = MergeOptions {
            update_notes: self.options.update_notes,
            update_notetypes: self.options.update_notetypes,
            merge_notetypes: self.options.merge_notetypes,
            with_scheduling: self.options.with_scheduling,
            with_deck_configs: self.options.with_deck_configs,
        };
        let schedule = ImportSchedule {
            clock,
            usn: target_usn,
            options,
        };
        let mut state =
            MergeState::new(&transaction, &target_metadata, schedule)?;
        state.set_media_count(self.media_count);
        MetadataMerge {
            target: &mut target_metadata,
            source: &source_metadata,
            state: &mut state,
        }
        .run()?;

        if self.renames.is_empty()
            && try_fast_copy(&transaction, &mut state, &source_metadata)?
        {
        } else {
            merge_notes(&transaction, &mut state)?;
            merge_cards(&transaction, &mut state)?;
            merge_revlog(&transaction, &mut state)?;
        }
        write_metadata(&transaction, &target_metadata, &state)?;
        write_col_stamp(&transaction, &state)?;
        ensure_standard_indexes(&transaction)?;

        transaction
            .commit()
            .map_err(db_error("cannot commit imported collection"))?;
        Ok(state.into_report())
    }
}

fn prepare_import_indexes(
    transaction: &Transaction<'_>,
) -> Result<(), FormatError> {
    let incoming_notes: i64 = transaction
        .query_row("SELECT COUNT(*) FROM incoming.notes", [], |row| row.get(0))
        .map_err(db_error("cannot count package notes"))?;
    if incoming_notes > 1_000 {
        transaction
            .execute_batch(
                "DROP INDEX IF EXISTS main.ix_notes_csum; \
                 DROP INDEX IF EXISTS main.ix_notes_usn; \
                 DROP INDEX IF EXISTS main.ix_cards_sched; \
                 DROP INDEX IF EXISTS main.ix_notes_guid; \
                 DROP INDEX IF EXISTS main.ix_cards_nid; \
                 DROP INDEX IF EXISTS main.ix_revlog_cid; \
                 DROP INDEX IF EXISTS main.ix_cards_usn; \
                 DROP INDEX IF EXISTS main.ix_revlog_usn;",
            )
            .map_err(db_error("cannot drop import indexes"))?;
    }
    Ok(())
}

struct MetadataMerge<'a> {
    target: &'a mut Metadata,
    source: &'a Metadata,
    state: &'a mut MergeState,
}

impl MetadataMerge<'_> {
    fn run(self) -> Result<(), FormatError> {
        let Self {
            target,
            source,
            state,
        } = self;
        let presets =
            merge_presets(&mut target.presets, &source.presets, state)?;
        state.set_preset_map(presets);
        state.copy_preset_blobs(target, source);
        let decks = merge_decks(target, source, state)?;
        state.set_deck_map(decks);
        let models = merge_models(&mut target.models, source, state)?;
        state.set_model_map(models);
        state.copy_template_blob_overrides(target);
        Ok(())
    }
}

fn day_number(now_secs: i64, crt: i64) -> Result<i64, FormatError> {
    now_secs
        .checked_sub(crt)
        .map(|elapsed| elapsed.div_euclid(DAY_SECS))
        .ok_or_else(|| FormatError::new("invalid collection creation time"))
}

fn map_is_identity(map: &FieldMap) -> bool {
    if map.positions.len() != map.len {
        return false;
    }
    map.positions
        .iter()
        .enumerate()
        .all(|(position, target)| u16::try_from(position).ok() == *target)
}

impl MergeState {
    fn new(
        connection: &Connection,
        target: &Metadata,
        schedule: ImportSchedule,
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
        let clock = schedule.clock;
        Ok(Self {
            next_id: maximum.checked_add(1).ok_or_else(|| {
                FormatError::new("identifier overflow while importing package")
            })?,
            usn: schedule.usn,
            now_secs: clock.now_secs,
            source_day_delta: clock.source_day_delta,
            source_today: clock.source_today,
            target_today: clock.target_today,
            options: schedule.options,
            used_revlog_ids: if schedule.options.with_scheduling {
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

    fn identity_by_model(&self) -> HashMap<i64, bool> {
        let mut identity = HashMap::new();
        for (mid, map) in &self.field_maps {
            let ordered = map_is_identity(map);
            let _ = identity.insert(*mid, ordered);
        }
        identity
    }

    fn reorder_note_fields(&self, note: &mut NoteRow) {
        let Some(fields) = self.field_maps.get(&note.mid) else {
            return;
        };
        if fields.is_empty() {
            return;
        }
        note.fields = notes::reorder_fields(&note.fields, fields);
    }

    const fn set_media_count(&mut self, media: usize) {
        self.report.media = media;
    }

    fn into_report(self) -> ImportReport {
        self.report
    }

    fn unscheduled_due(&self) -> i64 {
        i64::try_from(self.report.cards).unwrap_or(i64::MAX)
    }

    fn count_note(&mut self, count: NoteCount) -> Result<(), FormatError> {
        let slot = match count {
            NoteCount::Empty => &mut self.report.note_outcomes.empty,
            NoteCount::Conflicting => {
                &mut self.report.note_outcomes.conflicting
            }
            NoteCount::Duplicate => &mut self.report.note_outcomes.duplicate,
            NoteCount::Updated => &mut self.report.note_outcomes.updated,
            NoteCount::New => &mut self.report.note_outcomes.new,
        };
        ImportCounts::increment(slot)
    }

    fn count_notetype(
        &mut self,
        count: NotetypeCount,
    ) -> Result<(), FormatError> {
        let slot = match count {
            NotetypeCount::Conflicting => {
                &mut self.report.notetype_outcomes.conflicting
            }
            NotetypeCount::New => &mut self.report.notetype_outcomes.new,
            NotetypeCount::Updated => {
                &mut self.report.notetype_outcomes.updated
            }
            NotetypeCount::Duplicate => {
                &mut self.report.notetype_outcomes.duplicate
            }
        };
        ImportCounts::increment(slot)
    }

    fn count_deck(&mut self, count: DeckCount) -> Result<(), FormatError> {
        let slot = match count {
            DeckCount::Updated => &mut self.report.deck_outcomes.updated,
            DeckCount::New => &mut self.report.deck_outcomes.new,
        };
        ImportCounts::increment(slot)
    }

    fn count_preset(&mut self, count: PresetCount) -> Result<(), FormatError> {
        let slot = match count {
            PresetCount::Duplicate => {
                &mut self.report.preset_outcomes.duplicate
            }
            PresetCount::New => &mut self.report.preset_outcomes.new,
        };
        ImportCounts::increment(slot)
    }

    fn count_cards_missing(&mut self) -> Result<(), FormatError> {
        ImportCounts::increment(&mut self.report.cards_missing)
    }

    fn count_card(&mut self) -> Result<(), FormatError> {
        ImportCounts::increment(&mut self.report.cards)
    }

    fn count_revlog(&mut self) -> Result<(), FormatError> {
        ImportCounts::increment(&mut self.report.revlogs)
    }

    fn bump_notes(&mut self) -> Result<(), FormatError> {
        self.report.notes = self
            .report
            .notes
            .checked_add(1)
            .ok_or_else(|| FormatError::new("too many imported notes"))?;
        Ok(())
    }

    fn set_preset_map(&mut self, map: BTreeMap<i64, i64>) {
        self.preset_map.extend(map);
    }

    fn mapped_preset(&self, source_id: i64) -> i64 {
        self.preset_map
            .get(&source_id)
            .copied()
            .unwrap_or(source_id)
    }

    fn copy_preset_blobs(&self, target: &mut Metadata, source: &Metadata) {
        let blobs: Vec<(i64, Vec<u8>)> = self
            .preset_map
            .iter()
            .filter(|(old_id, new_id)| {
                old_id != new_id && self.changed_presets.contains(new_id)
            })
            .filter_map(|(old_id, new_id)| {
                let blob = source.preset_blobs.get(old_id)?;
                Some((*new_id, blob.clone()))
            })
            .collect();
        target.preset_blobs.extend(blobs);
    }

    fn copy_template_blob_overrides(&self, target: &mut Metadata) {
        for ((ntid, ord), blob) in &self.template_blob_overrides {
            let _ = target.template_blobs.insert((*ntid, *ord), blob.clone());
        }
    }

    fn mark_preset_changed(&mut self, id: i64) {
        let _ = self.changed_presets.insert(id);
    }

    fn preset_changed(&self, id: i64) -> bool {
        self.changed_presets.contains(&id)
    }

    fn set_deck_map(&mut self, map: BTreeMap<i64, i64>) {
        self.deck_map.extend(map);
    }

    fn deck_mapping(&self, source_id: i64) -> Option<i64> {
        self.deck_map.get(&source_id).copied()
    }

    fn mapped_deck(&self, source_id: i64) -> i64 {
        self.deck_map.get(&source_id).copied().unwrap_or(source_id)
    }

    fn set_model_map(&mut self, map: BTreeMap<i64, i64>) {
        self.model_map.extend(map);
    }

    fn mapped_model(&self, source_mid: i64) -> Option<i64> {
        self.model_map.get(&source_mid).copied()
    }

    fn allows_fast_copy(&self) -> bool {
        self.options.with_scheduling
            && self.source_day_delta == 0
            && self.restricted_templates.is_empty()
            && self
                .deck_map
                .iter()
                .all(|(source_id, target_id)| source_id == target_id)
    }

    fn identity_model_mapping(&self, mid: i64, sort_field: usize) -> bool {
        self.mapped_model(mid) == Some(mid)
            && self.field_maps.get(&mid).is_some_and(map_is_identity)
            && self.sort_fields.get(&mid).copied().unwrap_or_default()
                == sort_field
            && self.template_maps.get(&mid).is_some_and(|templates| {
                templates
                    .iter()
                    .all(|(source_ord, target_ord)| source_ord == target_ord)
            })
    }

    fn sort_field_entries(&self) -> impl Iterator<Item = (i64, usize)> + '_ {
        self.sort_fields.iter().map(|(mid, index)| (*mid, *index))
    }

    const fn import_usn(&self) -> i32 {
        self.usn
    }

    const fn record_fast_copy(&mut self, notes: usize, cards: usize) {
        self.report.notes = notes;
        self.report.cards = cards;
        self.report.note_outcomes.new = notes;
    }

    const fn record_fast_empty(&mut self, empty: usize) {
        self.report.note_outcomes.empty = empty;
    }

    fn record_model_maps(&mut self, mapping: ModelMapping) {
        let _ = self.field_maps.insert(mapping.source_id, mapping.field_map);
        let _ = self
            .sort_fields
            .insert(mapping.source_id, mapping.sort_field);
        let _ = self
            .template_maps
            .insert(mapping.source_id, mapping.templates);
    }

    fn set_template_maps(
        &mut self,
        source_id: i64,
        templates: BTreeMap<i64, i64>,
    ) {
        let _ = self.template_maps.insert(source_id, templates);
    }

    fn sort_field_for(&self, source_mid: i64) -> usize {
        self.sort_fields
            .get(&source_mid)
            .copied()
            .unwrap_or_default()
    }

    fn map_note(&mut self, source_id: i64, target: Option<i64>) {
        let _ = self.note_map.insert(source_id, target);
    }

    fn mapped_note(&self, source_id: i64) -> Option<i64> {
        self.note_map.get(&source_id).copied().flatten()
    }

    fn map_card(&mut self, source_id: i64, target: Option<i64>) {
        let _ = self.card_map.insert(source_id, target);
    }

    fn mapped_card(&self, source_id: i64) -> Option<i64> {
        self.card_map.get(&source_id).copied().flatten()
    }

    fn set_note_model(&mut self, note_id: i64, source_mid: i64) {
        let _ = self.note_model.insert(note_id, source_mid);
    }

    fn note_model_of(&self, note_id: i64) -> Option<i64> {
        self.note_model.get(&note_id).copied()
    }

    fn set_kind_blob(&mut self, id: i64, blob: Vec<u8>) {
        let _ = self.kind_blobs_new.insert(id, blob);
    }

    fn kind_blob(&self, id: i64) -> Option<Vec<u8>> {
        self.kind_blobs_new.get(&id).cloned()
    }

    fn set_parent_rename(&mut self, key: String, name: String) {
        let _ = self.parent_renames.insert(key, name);
    }

    fn parent_rename(&self, key: &str) -> Option<String> {
        self.parent_renames.get(key).cloned()
    }

    fn accept_mtime(&mut self, id: i64, mtime: i64) {
        let _ = self.accepted_mtimes.insert(id, mtime);
    }

    fn accepted_mtime(&self, id: i64) -> Option<i64> {
        self.accepted_mtimes.get(&id).copied()
    }

    fn mark_model_changed(&mut self, id: i64) {
        let _ = self.changed_models.insert(id);
    }

    fn model_changed(&self, id: i64) -> bool {
        self.changed_models.contains(&id)
    }

    fn restrict_templates(&mut self, id: i64) {
        let _ = self.restricted_templates.insert(id);
    }

    fn templates_restricted(&self, id: i64) -> bool {
        self.restricted_templates.contains(&id)
    }

    fn mark_cloze_model(&mut self, id: i64) {
        let _ = self.cloze_models.insert(id);
    }

    fn is_cloze_model(&self, id: i64) -> bool {
        self.cloze_models.contains(&id)
    }

    fn revlog_id_used(&self, id: i64) -> bool {
        self.used_revlog_ids.contains(&id)
    }

    fn mark_revlog_id(&mut self, id: i64) {
        let _ = self.used_revlog_ids.insert(id);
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
    let label = format!("cannot read identifiers from {prefix}.{table}");
    connection.query_all(Query::new(&sql, &label), |row| row.get::<_, i64>(0))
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

const fn should_update(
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
