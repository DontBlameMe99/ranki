//! Rewriting and merging the notes of an incoming collection.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;

use crate::FormatError;
use crate::ImportCounts;
use crate::error::db_error;
use crate::media::MediaRename;
use crate::media::ReferenceMatcher;

use super::MergeState;
use super::NoteRow;
use super::claim_id;
use super::should_update;
use super::text_value;

pub(super) fn rewrite_incoming_notes(
    connection: &Connection,
    renames: &[MediaRename],
) -> Result<(), FormatError> {
    if renames.is_empty() {
        return Ok(());
    }
    let matcher = ReferenceMatcher::new(renames);
    let mut statement = connection
        .prepare_cached("SELECT id, flds, sfld FROM incoming.notes")
        .map_err(db_error("cannot read package notes"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                text_value(row.get::<_, SqlValue>(2)?),
            ))
        })
        .map_err(db_error("cannot read package notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package notes"))?;
    drop(statement);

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
    let mut statement = connection
        .prepare(&sql)
        .map_err(db_error("cannot read package notes"))?;
    let rows = statement
        .query_map([], |row| {
            Ok(NoteRow {
                id: row.get(0)?,
                guid: row.get(1)?,
                mid: row.get(2)?,
                modified: row.get(3)?,
                tags: row.get(4)?,
                fields: text_value(row.get::<_, SqlValue>(5)?),
                sort_field: text_value(row.get::<_, SqlValue>(6)?),
                checksum: row.get(7)?,
                flags: row.get(8)?,
                data: text_value(row.get::<_, SqlValue>(9)?),
            })
        })
        .map_err(db_error("cannot read package notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package notes"))?;
    Ok(rows)
}

pub(super) fn merge_notes(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    let mut existing: HashMap<String, (i64, i64, i64)> = HashMap::new();
    let mut statement = transaction
        .prepare("SELECT id, guid, mid, mod FROM main.notes")
        .map_err(db_error("cannot read existing notes"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .map_err(db_error("cannot read existing notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read existing notes"))?;
    drop(statement);
    for (id, guid, mid, modified) in rows {
        let _ = existing.insert(guid, (id, mid, modified));
    }
    let mut used: HashSet<i64> =
        existing.values().map(|(id, _, _)| *id).collect();
    let incoming = read_notes(transaction, "incoming")?;
    let mut seen_tags = HashSet::new();
    let distinct_tags: Vec<String> = incoming
        .iter()
        .filter(|note| seen_tags.insert(note.tags.as_str()))
        .map(|note| note.tags.clone())
        .collect();
    let canonified_tags = ranki_storage::canonify_tags_batch(
        &distinct_tags,
        transaction,
        state.usn,
    )
    .map_err(|error| {
        FormatError::with_source("cannot register imported tags", error)
    })?;
    let tag_cache: HashMap<String, String> =
        distinct_tags.into_iter().zip(canonified_tags).collect();
    let mut card_counts: BTreeMap<i64, usize> = BTreeMap::new();
    let mut counts_statement = transaction
        .prepare("SELECT nid, COUNT(*) FROM incoming.cards GROUP BY nid")
        .map_err(db_error("cannot read package cards"))?;
    let count_rows = counts_statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .map_err(db_error("cannot read package cards"))?;
    for row in count_rows {
        let (nid, count) =
            row.map_err(db_error("cannot read package cards"))?;
        let _ = card_counts
            .insert(nid, usize::try_from(count).unwrap_or(usize::MAX));
    }
    drop(counts_statement);

    let mut pending: Vec<NoteInsert> = Vec::new();
    let mut update = transaction
        .prepare_cached(
            "UPDATE main.notes SET mid = ?, mod = ?, usn = ?, tags = ?, flds = ?, sfld = ?, csum = ?, flags = ?, data = ?
             WHERE id = ?",
        )
        .map_err(db_error("cannot update imported note"))?;
    let identity_by_model: HashMap<i64, bool> = state
        .field_maps
        .iter()
        .map(|(mid, map)| {
            (
                *mid,
                map.positions.len() == map.len
                    && map.positions.iter().enumerate().all(
                        |(position, target)| {
                            *target == u16::try_from(position).ok()
                        },
                    ),
            )
        })
        .collect();
    for mut note in incoming {
        if note.id <= 0
            || note.mid <= 0
            || note.modified < 0
            || note.guid.is_empty()
        {
            return Err(FormatError::new("invalid note record in package"));
        }
        if card_counts.get(&note.id).copied().unwrap_or_default() == 0 {
            let _ =
                ImportCounts::increment(&mut state.report.note_outcomes.empty);
        }
        let model_id =
            state.model_map.get(&note.mid).copied().unwrap_or(note.mid);
        let sort_index = state
            .sort_fields
            .get(&note.mid)
            .copied()
            .unwrap_or_default();
        let identity =
            identity_by_model.get(&note.mid).copied().unwrap_or(false);
        if !identity
            && let Some(fields) = state.field_maps.get(&note.mid)
            && !fields.is_empty()
        {
            note.fields = reorder_fields(&note.fields, fields);
        }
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
        note.tags = tag_cache.get(&note.tags).cloned().unwrap_or_default();
        let _ = state.note_model.insert(note.id, note.mid);
        if let Some((target_id, target_mid, target_modified)) =
            existing.get(&note.guid).copied()
        {
            if model_id != target_mid {
                let _ = state.note_map.insert(note.id, None);
                let _ = ImportCounts::increment(
                    &mut state.report.note_outcomes.conflicting,
                );
                continue;
            }
            if !should_update(
                state.options.update_notes,
                target_modified,
                note.modified,
            ) {
                let _ = state.note_map.insert(note.id, Some(target_id));
                let _ = ImportCounts::increment(
                    &mut state.report.note_outcomes.duplicate,
                );
                continue;
            }
            // A duplicate-guid note may still sit in `pending`; the
            // update must see its row.
            flush_note_inserts(transaction, &mut pending)?;
            update
                .execute(params![
                    model_id,
                    note.modified,
                    state.usn,
                    note.tags.clone(),
                    note.fields.clone(),
                    note.sort_field,
                    note.checksum,
                    note.flags,
                    note.data,
                    target_id,
                ])
                .map_err(db_error("cannot update imported note"))?;
            let _ = state.note_map.insert(note.id, Some(target_id));
            let _ = ImportCounts::increment(
                &mut state.report.note_outcomes.updated,
            );
            state.report.notes =
                state.report.notes.checked_add(1).ok_or_else(|| {
                    FormatError::new("too many imported notes")
                })?;
            let _ = existing
                .insert(note.guid, (target_id, model_id, note.modified));
            continue;
        }
        let id = claim_id(state, &mut used, note.id)?;
        pending.push((
            id,
            note.guid.clone(),
            model_id,
            note.modified,
            state.usn,
            note.tags,
            note.fields,
            note.sort_field,
            note.checksum,
            note.flags,
            note.data,
        ));
        if pending.len() >= 64 {
            flush_note_inserts(transaction, &mut pending)?;
        }
        let _ = state.note_map.insert(note.id, Some(id));
        let _ = existing.insert(note.guid, (id, model_id, note.modified));
        let _ = ImportCounts::increment(&mut state.report.note_outcomes.new);
        state.report.notes = state
            .report
            .notes
            .checked_add(1)
            .ok_or_else(|| FormatError::new("too many imported notes"))?;
    }
    flush_note_inserts(transaction, &mut pending)?;
    Ok(())
}

type NoteInsert = (
    i64,
    String,
    i64,
    i64,
    i32,
    String,
    String,
    String,
    i64,
    i32,
    String,
);

/// Inserts collected notes in multi-row statements: one execute per
/// chunk instead of one per note. Chunks stay under the oldest SQLite
/// parameter limit.
fn flush_note_inserts(
    transaction: &Transaction<'_>,
    pending: &mut Vec<NoteInsert>,
) -> Result<(), FormatError> {
    for chunk in pending.chunks(64) {
        let mut sql = String::from(
            "INSERT INTO main.notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) VALUES ",
        );
        let mut parameters: Vec<SqlValue> =
            Vec::with_capacity(chunk.len().saturating_mul(11));
        for (index, row) in chunk.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            sql.push_str("(?,?,?,?,?,?,?,?,?,?,?)");
            parameters.push(SqlValue::Integer(row.0));
            parameters.push(SqlValue::Text(row.1.clone()));
            parameters.push(SqlValue::Integer(row.2));
            parameters.push(SqlValue::Integer(row.3));
            parameters.push(SqlValue::Integer(i64::from(row.4)));
            parameters.push(SqlValue::Text(row.5.clone()));
            parameters.push(SqlValue::Text(row.6.clone()));
            parameters.push(SqlValue::Text(row.7.clone()));
            parameters.push(SqlValue::Integer(row.8));
            parameters.push(SqlValue::Integer(i64::from(row.9)));
            parameters.push(SqlValue::Text(row.10.clone()));
        }
        transaction
            .execute(&sql, rusqlite::params_from_iter(parameters))
            .map_err(db_error("cannot insert imported note"))?;
    }
    pending.clear();
    Ok(())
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
    fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
}
