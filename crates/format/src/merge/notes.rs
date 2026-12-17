use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::mem;

use rusqlite::CachedStatement;
use rusqlite::Connection;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;

use crate::FormatError;
use crate::ImportCounts;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;
use crate::media::MediaRename;
use crate::media::ReferenceMatcher;

use super::MergeState;
use super::NoteRow;
use super::claim_id;
use super::should_update;
use ranki_storage::sql_text;

pub(super) fn rewrite_incoming_notes(
    connection: &Connection,
    renames: &[MediaRename],
) -> Result<(), FormatError> {
    if renames.is_empty() {
        return Ok(());
    }
    let matcher = ReferenceMatcher::new(renames);
    let rows = connection.query_all(
        Query::new(
            "SELECT id, flds, sfld FROM incoming.notes",
            "cannot read package notes",
        ),
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                sql_text(row.get::<_, SqlValue>(2)?),
            ))
        },
    )?;

    let mut update = connection
        .prepare_cached(
            "UPDATE incoming.notes SET flds = ?, sfld = ? WHERE id = ?",
        )
        .map_err(db_error("cannot rewrite package media references"))?;
    for (id, fields, sort_field) in rows {
        let new_fields = matcher.rewrite_css(&fields);
        let new_sort = matcher.rewrite_css(&sort_field);
        if new_fields.as_ref() != fields.as_str()
            || new_sort.as_ref() != sort_field.as_str()
        {
            update
                .execute(params![new_fields.as_ref(), new_sort.as_ref(), id])
                .map_err(db_error("cannot rewrite package media references"))?;
        }
    }
    Ok(())
}

fn read_notes(
    connection: &Connection,
    prefix: &str,
) -> Result<Vec<NoteRow>, FormatError> {
    let sql = format!(
        "SELECT id, guid, mid, mod, tags, flds, sfld, csum, flags, data
         FROM {prefix}.notes ORDER BY id"
    );
    connection.query_all(Query::new(&sql, "cannot read package notes"), |row| {
        Ok(NoteRow {
            id: row.get(0)?,
            guid: row.get(1)?,
            mid: row.get(2)?,
            modified: row.get(3)?,
            tags: row.get(4)?,
            fields: sql_text(row.get::<_, SqlValue>(5)?),
            sort_field: sql_text(row.get::<_, SqlValue>(6)?),
            checksum: row.get(7)?,
            flags: row.get(8)?,
            data: sql_text(row.get::<_, SqlValue>(9)?),
        })
    })
}

pub(super) fn merge_notes(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    NoteImporter::new(transaction, state)?.run()
}

#[derive(Clone, Copy)]
struct ExistingNote {
    id: i64,
    model_id: i64,
    modified: i64,
}

struct NoteImporter<'a, 'conn> {
    transaction: &'a Transaction<'conn>,
    state: &'a mut MergeState,
    existing: HashMap<String, ExistingNote>,
    used: HashSet<i64>,
    card_counts: BTreeMap<i64, usize>,
    tag_cache: HashMap<String, String>,
    identity_by_model: HashMap<i64, bool>,
    pending: Vec<NoteInsert>,
    update: CachedStatement<'a>,
    incoming: Vec<NoteRow>,
}

impl<'a, 'conn> NoteImporter<'a, 'conn> {
    fn new(
        transaction: &'a Transaction<'conn>,
        state: &'a mut MergeState,
    ) -> Result<Self, FormatError> {
        let existing = read_existing_notes(transaction)?;
        let used = existing.values().map(|note| note.id).collect();
        let incoming = read_notes(transaction, "incoming")?;
        let tag_cache = canonify_note_tags(transaction, &incoming, state.usn)?;
        let card_counts = read_card_counts(transaction)?;
        let identity_by_model = identity_by_model(state);
        let update = transaction
            .prepare_cached(
                "UPDATE main.notes SET mid = ?, mod = ?, usn = ?, tags = ?, flds = ?, sfld = ?, csum = ?, flags = ?, data = ?
                 WHERE id = ?",
            )
            .map_err(db_error("cannot update imported note"))?;
        Ok(Self {
            transaction,
            state,
            existing,
            used,
            card_counts,
            tag_cache,
            identity_by_model,
            pending: Vec::new(),
            update,
            incoming,
        })
    }

    fn run(mut self) -> Result<(), FormatError> {
        let incoming = mem::take(&mut self.incoming);
        for note in incoming {
            self.import_note(note)?;
        }
        self.flush()
    }

    fn import_note(&mut self, mut note: NoteRow) -> Result<(), FormatError> {
        if note.id <= 0
            || note.mid <= 0
            || note.modified < 0
            || note.guid.is_empty()
        {
            return Err(FormatError::new("invalid note record in package"));
        }
        if self.card_counts.get(&note.id).copied().unwrap_or_default() == 0 {
            let _ = ImportCounts::increment(
                &mut self.state.report.note_outcomes.empty,
            );
        }
        let Some(model_id) = self.state.model_map.get(&note.mid).copied()
        else {
            return Err(FormatError::new(format!(
                "a note in the package uses model {} the package does not carry",
                note.mid
            )));
        };
        let sort_index = self
            .state
            .sort_fields
            .get(&note.mid)
            .copied()
            .unwrap_or_default();
        let identity = self
            .identity_by_model
            .get(&note.mid)
            .copied()
            .unwrap_or(false);
        if !identity {
            reorder_note_fields(self.state, &mut note);
        }
        apply_sort_fields(&mut note, sort_index);
        note.tags = self.tag_cache.get(&note.tags).cloned().unwrap_or_default();
        let _ = self.state.note_model.insert(note.id, note.mid);
        let existing = self.existing.get(&note.guid).copied();
        if let Some(record) = existing {
            return self.import_existing_note(note, record);
        }
        self.import_new_note(note, model_id)
    }

    fn import_existing_note(
        &mut self,
        note: NoteRow,
        existing: ExistingNote,
    ) -> Result<(), FormatError> {
        let Some(model_id) = self.state.model_map.get(&note.mid).copied()
        else {
            return Err(FormatError::new(format!(
                "a note in the package uses model {} the package does not carry",
                note.mid
            )));
        };
        let NoteRow {
            id,
            guid,
            modified,
            tags,
            fields,
            sort_field,
            checksum,
            flags,
            data,
            ..
        } = note;
        if model_id != existing.model_id {
            let _ = self.state.note_map.insert(id, None);
            let _ = ImportCounts::increment(
                &mut self.state.report.note_outcomes.conflicting,
            );
            return Ok(());
        }
        if !should_update(
            self.state.options.update_notes,
            existing.modified,
            modified,
        ) {
            let _ = self.state.note_map.insert(id, Some(existing.id));
            let _ = ImportCounts::increment(
                &mut self.state.report.note_outcomes.duplicate,
            );
            return Ok(());
        }
        self.flush()?;
        let usn = self.state.usn;
        self.update
            .execute(params![
                model_id,
                modified,
                usn,
                tags,
                fields,
                sort_field,
                checksum,
                flags,
                data,
                existing.id,
            ])
            .map_err(db_error("cannot update imported note"))?;
        let _ = self.state.note_map.insert(id, Some(existing.id));
        let _ = ImportCounts::increment(
            &mut self.state.report.note_outcomes.updated,
        );
        self.bump_notes()?;
        let _ = self.existing.insert(
            guid,
            ExistingNote {
                id: existing.id,
                model_id,
                modified,
            },
        );
        Ok(())
    }

    fn import_new_note(
        &mut self,
        note: NoteRow,
        model_id: i64,
    ) -> Result<(), FormatError> {
        let id = claim_id(self.state, &mut self.used, note.id)?;
        self.pending.push(NoteInsert {
            id,
            guid: note.guid.clone(),
            model_id,
            modified: note.modified,
            usn: self.state.usn,
            tags: note.tags,
            fields: note.fields,
            sort_field: note.sort_field,
            checksum: note.checksum,
            flags: note.flags,
            data: note.data,
        });
        if self.pending.len() >= 64 {
            self.flush()?;
        }
        let _ = self.state.note_map.insert(note.id, Some(id));
        let _ = self.existing.insert(
            note.guid,
            ExistingNote {
                id,
                model_id,
                modified: note.modified,
            },
        );
        let _ =
            ImportCounts::increment(&mut self.state.report.note_outcomes.new);
        self.bump_notes()
    }

    fn bump_notes(&mut self) -> Result<(), FormatError> {
        self.state.report.notes = self
            .state
            .report
            .notes
            .checked_add(1)
            .ok_or_else(|| FormatError::new("too many imported notes"))?;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), FormatError> {
        let mut insert = self
            .transaction
            .prepare_cached(
                "INSERT INTO main.notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .map_err(db_error("cannot insert imported note"))?;
        for row in &self.pending {
            insert
                .execute(params![
                    row.id,
                    row.guid,
                    row.model_id,
                    row.modified,
                    row.usn,
                    row.tags,
                    row.fields,
                    row.sort_field,
                    row.checksum,
                    row.flags,
                    row.data,
                ])
                .map_err(db_error("cannot insert imported note"))?;
        }
        self.pending.clear();
        Ok(())
    }
}

struct NoteInsert {
    id: i64,
    guid: String,
    model_id: i64,
    modified: i64,
    usn: i32,
    tags: String,
    fields: String,
    sort_field: String,
    checksum: i64,
    flags: i32,
    data: String,
}

fn read_existing_notes(
    transaction: &Transaction<'_>,
) -> Result<HashMap<String, ExistingNote>, FormatError> {
    let rows = transaction.query_all(
        Query::new(
            "SELECT id, guid, mid, mod FROM main.notes",
            "cannot read existing notes",
        ),
        |row| {
            Ok((
                row.get::<_, String>(1)?,
                ExistingNote {
                    id: row.get(0)?,
                    model_id: row.get(2)?,
                    modified: row.get(3)?,
                },
            ))
        },
    )?;
    let mut existing = HashMap::new();
    for (guid, note) in rows {
        let _ = existing.insert(guid, note);
    }
    Ok(existing)
}

fn canonify_note_tags(
    transaction: &Transaction<'_>,
    incoming: &[NoteRow],
    usn: i32,
) -> Result<HashMap<String, String>, FormatError> {
    let mut seen_tags = HashSet::new();
    let distinct_tags: Vec<String> = incoming
        .iter()
        .filter(|note| seen_tags.insert(note.tags.as_str()))
        .map(|note| note.tags.clone())
        .collect();
    let canonified_tags =
        ranki_storage::canonify_tags_batch(&distinct_tags, transaction, usn)
            .map_err(|error| {
                FormatError::with_source("cannot register imported tags", error)
            })?;
    Ok(distinct_tags.into_iter().zip(canonified_tags).collect())
}

fn read_card_counts(
    transaction: &Transaction<'_>,
) -> Result<BTreeMap<i64, usize>, FormatError> {
    let rows = transaction.query_all(
        Query::new(
            "SELECT nid, COUNT(*) FROM incoming.cards GROUP BY nid",
            "cannot read package cards",
        ),
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )?;
    let mut counts = BTreeMap::new();
    for (nid, count) in rows {
        let _ =
            counts.insert(nid, usize::try_from(count).unwrap_or(usize::MAX));
    }
    Ok(counts)
}

fn identity_by_model(state: &MergeState) -> HashMap<i64, bool> {
    let mut identity = HashMap::new();
    for (mid, map) in &state.field_maps {
        let ordered = map.positions.len() == map.len
            && map.positions.iter().enumerate().all(|(position, target)| {
                *target == u16::try_from(position).ok()
            });
        let _ = identity.insert(*mid, ordered);
    }
    identity
}

fn reorder_note_fields(state: &MergeState, note: &mut NoteRow) {
    let Some(fields) = state.field_maps.get(&note.mid) else {
        return;
    };
    if fields.is_empty() {
        return;
    }
    note.fields = reorder_fields(&note.fields, fields);
}

fn apply_sort_fields(note: &mut NoteRow, sort_index: usize) {
    let mut parts = note.fields.split('\u{001f}');
    let first = parts.next().unwrap_or_default();
    if sort_index == 0 {
        let (checksum, sort_field) =
            ranki_storage::checksum_and_sort_field(first);
        note.checksum = checksum;
        note.sort_field = sort_field;
    } else {
        note.checksum =
            ranki_storage::csum_value(ranki_storage::checksum(first));
        let sort_raw =
            parts.nth(sort_index.saturating_sub(1)).unwrap_or_default();
        note.sort_field = ranki_storage::stripped_field(sort_raw, true);
    }
}

fn reorder_fields(fields: &str, map: &FieldMap) -> String {
    let mut result: Vec<Option<&str>> = vec![None; map.len];
    for (position, value) in fields.split('\u{001f}').enumerate() {
        if let Some(Some(target)) = map.positions.get(position)
            && let Some(entry) = result.get_mut(usize::from(*target))
        {
            *entry = Some(value);
        }
    }
    result
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect::<Vec<_>>()
        .join("\u{001f}")
}

#[derive(Clone, Debug, Default)]
pub(super) struct FieldMap {
    pub(super) positions: Vec<Option<u16>>,
    pub(super) len: usize,
}

impl FieldMap {
    const fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
}
