use std::collections::HashSet;
use std::fmt::Write as _;

use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;

use crate::FormatError;
use crate::error::QueryExt as _;
use crate::error::db_error;

use super::MergeState;
use super::Metadata;

const MAX_INLINE_TAG_CHANGES: usize = 64;

pub(super) fn try_fast_copy(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
    source: &Metadata,
) -> Result<bool, FormatError> {
    if !state.allows_fast_copy()
        || !validate_incoming(transaction)?
        || !identity_models(transaction, state, source)?
    {
        return Ok(false);
    }
    let linked_notes: i64 = transaction
        .query_row(
            "SELECT COUNT(DISTINCT nid) FROM incoming.cards",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot count package cards"))?;
    let raw_tags = transaction.query_all(
        crate::error::Query::new(
            "SELECT tags FROM incoming.notes GROUP BY tags ORDER BY MIN(id)",
            "cannot read package tags",
        ),
        |row| row.get::<_, String>(0),
    )?;
    let usn = state.import_usn();
    let canonified =
        ranki_storage::canonify_tags_batch(&raw_tags, transaction, usn)
            .map_err(|error| {
                FormatError::with_source("cannot register imported tags", error)
            })?;
    let changes: Vec<(String, String)> = raw_tags
        .into_iter()
        .zip(canonified)
        .filter(|(raw, canonical)| raw != canonical)
        .collect();
    let inserted_notes = insert_notes(transaction, &changes, state)?;
    let inserted_cards = insert_cards(transaction, usn)?;
    let empty = inserted_notes
        .saturating_sub(usize::try_from(linked_notes).unwrap_or(usize::MAX));
    state.record_fast_copy(inserted_notes, inserted_cards);
    state.record_fast_empty(empty);
    Ok(true)
}

fn validate_incoming(
    transaction: &Transaction<'_>,
) -> Result<bool, FormatError> {
    let (target_notes, target_cards, target_revlog): (i64, i64, i64) =
        transaction
            .query_row(
                "SELECT (SELECT COUNT(*) FROM main.notes), \
                 (SELECT COUNT(*) FROM main.cards), \
                 (SELECT COUNT(*) FROM main.revlog)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(db_error("cannot inspect collection for fast import"))?;
    if target_notes != 0 || target_cards != 0 || target_revlog != 0 {
        return Ok(false);
    }
    let revlog: i64 = transaction
        .query_row("SELECT COUNT(*) FROM incoming.revlog", [], |row| row.get(0))
        .map_err(db_error("cannot count package review log"))?;
    if revlog != 0 {
        return Ok(false);
    }
    let invalid_notes: i64 = transaction
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM incoming.notes \
             WHERE id <= 0 OR mid <= 0 OR mod < 0 OR guid = '') \
             OR EXISTS(SELECT 1 FROM incoming.notes GROUP BY guid HAVING COUNT(*) > 1)",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect package notes"))?;
    if invalid_notes != 0 {
        return Ok(false);
    }
    let invalid_cards: i64 = transaction
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM incoming.cards c \
             WHERE c.id <= 0 OR c.nid <= 0 OR c.ord < 0 \
             OR NOT EXISTS(SELECT 1 FROM incoming.notes n WHERE n.id = c.nid)) \
             OR EXISTS(SELECT 1 FROM incoming.cards GROUP BY nid, ord HAVING COUNT(*) > 1)",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect package cards"))?;
    Ok(invalid_cards == 0)
}

fn identity_models(
    transaction: &Transaction<'_>,
    state: &MergeState,
    source: &Metadata,
) -> Result<bool, FormatError> {
    let known: HashSet<i64> =
        source.models.iter().map(|model| model.id).collect();
    let mids = transaction.query_all(
        crate::error::Query::new(
            "SELECT DISTINCT mid FROM incoming.notes",
            "cannot read package note types",
        ),
        |row| row.get::<_, i64>(0),
    )?;
    if mids.iter().any(|mid| !known.contains(mid)) {
        return Ok(false);
    }
    Ok(source.models.iter().all(|model| {
        state.identity_model_mapping(
            model.id,
            usize::from(model.sort_field_index),
        )
    }))
}

fn sort_field_expression(state: &MergeState) -> String {
    let mut expression = String::from("CASE mid");
    for (mid, index) in state.sort_field_entries() {
        let _ = write!(expression, " WHEN {mid} THEN {index}");
    }
    expression.push_str(" ELSE 0 END");
    expression
}

fn insert_notes(
    transaction: &Transaction<'_>,
    changes: &[(String, String)],
    state: &MergeState,
) -> Result<usize, FormatError> {
    let sort_expr = sort_field_expression(state);
    let sfld = format!("ranki_import_sfld(flds, {sort_expr})");
    let csum = format!("ranki_import_csum(flds, {sort_expr})");
    let usn = state.import_usn();
    if changes.is_empty() {
        let sql = format!(
            "INSERT INTO main.notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
             SELECT id, guid, mid, mod, ?1, tags, flds, {sfld}, {csum}, flags, data FROM incoming.notes"
        );
        return transaction
            .execute(&sql, params![usn])
            .map_err(db_error("cannot insert imported notes"));
    }
    if changes.len() <= MAX_INLINE_TAG_CHANGES {
        let mut sql = String::from(
            "INSERT INTO main.notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
             SELECT id, guid, mid, mod, ?1, CASE tags",
        );
        let mut values = vec![SqlValue::Integer(i64::from(usn))];
        for (raw, canonical) in changes {
            sql.push_str(" WHEN ? THEN ?");
            values.push(SqlValue::Text(raw.clone()));
            values.push(SqlValue::Text(canonical.clone()));
        }
        let _ = write!(
            sql,
            " ELSE tags END, flds, {sfld}, {csum}, flags, data FROM incoming.notes"
        );
        return transaction
            .execute(&sql, params_from_iter(values))
            .map_err(db_error("cannot insert imported notes"));
    }
    let sql = format!(
        "INSERT INTO main.notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
         SELECT id, guid, mid, mod, ?1, tags, flds, {sfld}, {csum}, flags, data FROM incoming.notes"
    );
    let inserted = transaction
        .execute(&sql, params![usn])
        .map_err(db_error("cannot insert imported notes"))?;
    for (raw, canonical) in changes {
        transaction
            .execute(
                "UPDATE main.notes SET tags = ?1 WHERE tags = ?2",
                params![canonical, raw],
            )
            .map_err(db_error("cannot write imported tags"))?;
    }
    Ok(inserted)
}

fn insert_cards(
    transaction: &Transaction<'_>,
    usn: i32,
) -> Result<usize, FormatError> {
    transaction
        .execute(
            "INSERT INTO main.cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, \
             factor, reps, lapses, left, odue, odid, flags, data) \
             SELECT id, nid, did, ord, mod, ?1, type, queue, due, ivl, factor, reps, \
             lapses, left, odue, odid, flags, data FROM incoming.cards",
            params![usn],
        )
        .map_err(db_error("cannot insert imported cards"))
}
