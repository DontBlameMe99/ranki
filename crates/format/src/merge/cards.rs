//! Reading and merging the cards and review log of an incoming collection.

use std::collections::BTreeSet;
use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;

use crate::FormatError;
use crate::ImportCounts;
use crate::error::db_error;

use super::CardRow;
use super::MergeState;
use super::RevlogRow;
use super::claim_id;
use super::text_value;

fn read_cards(
    connection: &Connection,
    prefix: &str,
) -> Result<Vec<CardRow>, FormatError> {
    let sql = format!(
        "SELECT id, nid, did, ord, mod, type, queue, due, ivl, factor, reps,
                lapses, left, odue, odid, flags, data
         FROM {prefix}.cards ORDER BY id"
    );
    let mut statement = connection
        .prepare(&sql)
        .map_err(db_error("cannot read package cards"))?;
    let rows = statement
        .query_map([], |row| {
            Ok(CardRow {
                id: row.get(0)?,
                note_id: row.get(1)?,
                deck_id: row.get(2)?,
                ordinal: row.get(3)?,
                modified: row.get(4)?,
                kind: row.get(5)?,
                queue: row.get(6)?,
                due: row.get(7)?,
                interval: row.get(8)?,
                factor: row.get(9)?,
                reps: row.get(10)?,
                lapses: row.get(11)?,
                left: row.get(12)?,
                original_due: row.get(13)?,
                original_deck_id: row.get(14)?,
                flags: row.get(15)?,
                data: text_value(row.get::<_, SqlValue>(16)?),
            })
        })
        .map_err(db_error("cannot read package cards"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package cards"))?;
    Ok(rows)
}

fn shifted_due(
    value: i64,
    row: &CardRow,
    source_day_delta: i64,
) -> Result<i64, FormatError> {
    if !matches!(row.queue, 2 | 3) && row.kind != 2 {
        return Ok(value);
    }
    value.checked_sub(source_day_delta).ok_or_else(|| {
        FormatError::new("card due overflow while importing package")
    })
}

pub(super) fn merge_cards(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    let mut existing_ords = BTreeSet::new();
    let mut used: HashSet<i64> = HashSet::new();
    let mut statement = transaction
        .prepare("SELECT id, nid, ord FROM main.cards")
        .map_err(db_error("cannot read existing cards"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(db_error("cannot read existing cards"))?;
    for row in rows {
        let (id, nid, ord) =
            row.map_err(db_error("cannot read existing cards"))?;
        let _ = existing_ords.insert((nid, ord));
        let _ = used.insert(id);
    }
    drop(statement);
    let rows = read_cards(transaction, "incoming")?;
    let mut pending: Vec<CardInsert> = Vec::new();
    for row in rows {
        if row.id <= 0 || row.note_id <= 0 || row.ordinal < 0 {
            return Err(FormatError::new("invalid card record in package"));
        }
        let Some(note_id) = state.note_map.get(&row.note_id).copied().flatten()
        else {
            let _ = state.card_map.insert(row.id, None);
            let _ = ImportCounts::increment(&mut state.report.cards_missing);
            continue;
        };
        let source_mid = state.note_model.get(&row.note_id).copied();
        let restricted = source_mid
            .is_some_and(|mid| state.restricted_templates.contains(&mid))
            && !source_mid.is_some_and(|mid| state.cloze_models.contains(&mid));
        let template_map =
            source_mid.and_then(|mid| state.template_maps.get(&mid));
        let ordinal = match template_map {
            Some(map) => match map.get(&row.ordinal).copied() {
                Some(ordinal) => ordinal,
                None if restricted => {
                    let _ = state.card_map.insert(row.id, None);
                    continue;
                }
                None => row.ordinal,
            },
            None => row.ordinal,
        };
        if existing_ords.contains(&(note_id, ordinal)) {
            let _ = state.card_map.insert(row.id, None);
            continue;
        }
        let deck_id = state
            .deck_map
            .get(&row.deck_id)
            .copied()
            .unwrap_or(row.deck_id);
        let original_deck_id = if row.original_deck_id == 0 {
            0
        } else {
            state
                .deck_map
                .get(&row.original_deck_id)
                .copied()
                .unwrap_or(row.original_deck_id)
        };
        let card_deck_id =
            if state.options.with_scheduling || original_deck_id == 0 {
                deck_id
            } else {
                original_deck_id
            };
        let stored_original_deck_id = if state.options.with_scheduling {
            original_deck_id
        } else {
            0
        };
        let id = claim_id(state, &mut used, row.id)?;
        let (
            kind,
            queue,
            due,
            interval,
            factor,
            reps,
            lapses,
            left,
            original_due,
        ) = if state.options.with_scheduling {
            (
                row.kind,
                row.queue,
                shifted_due(row.due, &row, state.source_day_delta)?,
                row.interval,
                row.factor,
                row.reps,
                row.lapses,
                row.left,
                if row.original_due == 0 {
                    0
                } else {
                    shifted_due(row.original_due, &row, state.source_day_delta)?
                },
            )
        } else {
            (
                0,
                0,
                i64::try_from(state.report.cards).unwrap_or(i64::MAX),
                0,
                0,
                0,
                0,
                0,
                0,
            )
        };
        pending.push((
            id,
            note_id,
            card_deck_id,
            ordinal,
            row.modified,
            state.usn,
            kind,
            queue,
            due,
            interval,
            factor,
            reps,
            lapses,
            left,
            original_due,
            stored_original_deck_id,
            row.flags,
            row.data,
        ));
        if pending.len() >= 32 {
            flush_card_inserts(transaction, &mut pending)?;
        }
        let _ = state.card_map.insert(row.id, Some(id));
        let _ = existing_ords.insert((note_id, ordinal));
        MergeState::bump(&mut state.report.cards)?;
    }
    flush_card_inserts(transaction, &mut pending)?;
    Ok(())
}

type CardInsert = (
    i64,
    i64,
    i64,
    i64,
    i64,
    i32,
    i32,
    i32,
    i64,
    i32,
    i32,
    i32,
    i32,
    i32,
    i64,
    i64,
    i32,
    String,
);

/// Inserts collected cards in multi-row statements: one execute per
/// chunk instead of one per card. Chunks stay under the oldest SQLite
/// parameter limit.
fn flush_card_inserts(
    transaction: &Transaction<'_>,
    pending: &mut Vec<CardInsert>,
) -> Result<(), FormatError> {
    for chunk in pending.chunks(32) {
        let mut sql = String::from(
            "INSERT INTO main.cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, \
             factor, reps, lapses, left, odue, odid, flags, data) VALUES ",
        );
        let mut parameters: Vec<SqlValue> =
            Vec::with_capacity(chunk.len().saturating_mul(18));
        for (index, row) in chunk.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            sql.push_str("(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)");
            parameters.push(SqlValue::Integer(row.0));
            parameters.push(SqlValue::Integer(row.1));
            parameters.push(SqlValue::Integer(row.2));
            parameters.push(SqlValue::Integer(row.3));
            parameters.push(SqlValue::Integer(row.4));
            parameters.push(SqlValue::Integer(i64::from(row.5)));
            parameters.push(SqlValue::Integer(i64::from(row.6)));
            parameters.push(SqlValue::Integer(i64::from(row.7)));
            parameters.push(SqlValue::Integer(row.8));
            parameters.push(SqlValue::Integer(i64::from(row.9)));
            parameters.push(SqlValue::Integer(i64::from(row.10)));
            parameters.push(SqlValue::Integer(i64::from(row.11)));
            parameters.push(SqlValue::Integer(i64::from(row.12)));
            parameters.push(SqlValue::Integer(i64::from(row.13)));
            parameters.push(SqlValue::Integer(row.14));
            parameters.push(SqlValue::Integer(row.15));
            parameters.push(SqlValue::Integer(i64::from(row.16)));
            parameters.push(SqlValue::Text(row.17.clone()));
        }
        transaction
            .execute(&sql, rusqlite::params_from_iter(parameters))
            .map_err(db_error("cannot insert imported card"))?;
    }
    pending.clear();
    Ok(())
}

pub(super) fn merge_revlog(
    transaction: &Transaction<'_>,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    if !state.options.with_scheduling {
        return Ok(());
    }
    let mut message = transaction
        .prepare(
            "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type
                  FROM incoming.revlog ORDER BY id",
        )
        .map_err(db_error("cannot read package review log"))?;
    let rows = message
        .query_map([], |row| {
            Ok(RevlogRow {
                id: row.get(0)?,
                card_id: row.get(1)?,
                ease: row.get(3)?,
                interval: row.get(4)?,
                last_interval: row.get(5)?,
                factor: row.get(6)?,
                time_ms: row.get(7)?,
                kind: row.get(8)?,
            })
        })
        .map_err(db_error("cannot read package review log"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package review log"))?;
    drop(message);

    let mut insert = transaction
        .prepare_cached(
            "INSERT INTO main.revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .map_err(db_error("cannot insert imported review log entry"))?;
    for row in rows {
        if row.id <= 0 {
            return Err(FormatError::new(
                "invalid review log entry in package",
            ));
        }
        if state.used_revlog_ids.contains(&row.id) {
            continue;
        }
        let Some(card_id) = state.card_map.get(&row.card_id).copied().flatten()
        else {
            continue;
        };
        let _ = state.used_revlog_ids.insert(row.id);
        insert
            .execute(params![
                row.id,
                card_id,
                state.usn,
                row.ease,
                row.interval,
                row.last_interval,
                row.factor,
                row.time_ms,
                row.kind,
            ])
            .map_err(db_error("cannot insert imported review log entry"))?;
        MergeState::bump(&mut state.report.revlogs)?;
    }
    Ok(())
}
