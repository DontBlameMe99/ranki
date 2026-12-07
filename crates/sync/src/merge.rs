//! Replaying one copy's pending changes onto a downloaded collection.
//!
//! A merge runs when both copies changed since the last sync while their
//! structure stamps still match, so neither side added a field, template, deck
//! or preset the other has not seen. The downloaded collection is the base, so
//! what the other side deleted stays deleted, and the rows this copy changed
//! since the last sync are replayed onto it.
//!
//! The result is what both sides keep. Rows that only one copy changed are
//! taken as they are. A row both copies changed keeps the later modification
//! time, and a tie keeps the local one, which is the order `AnkiWeb` applies to
//! a change from either side.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, params, params_from_iter,
};

use crate::client::UploadStamps;
use crate::client::register_collations;
use crate::client::stamp_for_upload;
use crate::error::{Result, SyncError};

/// Card deletion marker in the `graves` table.
const CARD_GRAVE: i64 = 0;
/// Note deletion marker in the `graves` table.
const NOTE_GRAVE: i64 = 1;
/// Deck deletion marker in the `graves` table.
const DECK_GRAVE: i64 = 2;

/// One merge: the download to replay onto, and the rows to replay.
pub struct Merge<'a> {
    /// Downloaded collection that becomes the merged one.
    pub path: &'a Path,
    /// Rows this copy changed since the last sync.
    pub pending: &'a Pending,
    /// Server USN this copy last saw.
    pub since_usn: i32,
    /// Stamps the merged collection carries for its upload.
    pub stamps: &'a UploadStamps,
}

/// Rows this copy changed since the last sync.
pub struct Pending {
    notes: Table,
    cards: Table,
    revlog: Table,
    graves: Vec<(i64, i64)>,
    /// A deck was deleted here, so the two structures no longer match.
    pub deck_graves: bool,
}

/// Ids the other side deleted since the last sync.
struct Deleted {
    cards: HashSet<i64>,
    notes: HashSet<i64>,
}

/// Rows of one table, with the column names that index them.
struct Table {
    name: &'static str,
    id: usize,
    modified: Option<usize>,
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
}

/// Reads the rows this copy changed since its last successful sync.
///
/// A row is pending when it carries the pending USN, or when its USN is past
/// the server's last one, which is how an import labels the rows it wrote.
pub fn read_pending(path: &Path, since_usn: i32) -> Result<Pending> {
    let connection = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let graves = read_graves(&connection, since_usn)?;
    let deck_graves = graves.iter().any(|(_, kind)| *kind == DECK_GRAVE);
    Ok(Pending {
        notes: read_table(&connection, "notes", since_usn)?,
        cards: read_table(&connection, "cards", since_usn)?,
        revlog: read_table(&connection, "revlog", since_usn)?,
        graves,
        deck_graves,
    })
}

/// Replays the pending rows onto the download and stamps it for upload.
pub fn apply(merge: &Merge<'_>) -> Result<()> {
    let mut connection = open(merge.path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let deleted = recent_graves(&connection, merge.since_usn)?;
    replay(&mut connection, merge, &deleted)
}

fn replay(
    connection: &mut Connection,
    merge: &Merge<'_>,
    deleted: &Deleted,
) -> Result<()> {
    let transaction = connection.transaction()?;
    for (id, kind) in &merge.pending.graves {
        drop_grave(&transaction, (*id, *kind))?;
    }
    merge_notes(&transaction, &merge.pending.notes, deleted)?;
    merge_cards(&transaction, &merge.pending.cards, deleted)?;
    merge_revlog(&transaction, &merge.pending.revlog)?;
    stamp_for_upload(&transaction, merge.stamps)?;
    transaction.commit()?;
    Ok(())
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, flags)?;
    register_collations(&connection)?;
    Ok(connection)
}

/// Applies one local deletion to the download and keeps its marker, so the
/// other side learns about it from the merged collection.
fn drop_grave(connection: &Connection, (id, kind): (i64, i64)) -> Result<()> {
    if kind == NOTE_GRAVE {
        delete_note(connection, id)?;
    } else {
        delete_card(connection, id)?;
    }
    connection.execute(
        "DELETE FROM graves WHERE oid = ?1 AND type = ?2",
        params![id, kind],
    )?;
    connection.execute(
        "INSERT INTO graves (oid, type, usn) VALUES (?1, ?2, -1)",
        params![id, kind],
    )?;
    Ok(())
}

fn read_graves(
    connection: &Connection,
    since_usn: i32,
) -> Result<Vec<(i64, i64)>> {
    if columns(connection, "graves")?.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare("SELECT oid, type FROM graves WHERE usn = -1 OR usn >= ?1")?;
    let mut rows = statement.query(params![since_usn])?;
    let mut graves = Vec::new();
    while let Some(row) = rows.next()? {
        graves.push((row.get(0)?, row.get(1)?));
    }
    Ok(graves)
}

fn recent_graves(connection: &Connection, since_usn: i32) -> Result<Deleted> {
    let mut deleted = Deleted {
        cards: HashSet::new(),
        notes: HashSet::new(),
    };
    if columns(connection, "graves")?.is_empty() {
        return Ok(deleted);
    }
    let mut statement =
        connection.prepare("SELECT oid, type FROM graves WHERE usn >= ?1")?;
    let mut rows = statement.query(params![since_usn])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let kind: i64 = row.get(1)?;
        if kind == NOTE_GRAVE {
            deleted.notes.insert(id);
        } else if kind == CARD_GRAVE {
            deleted.cards.insert(id);
        }
    }
    Ok(deleted)
}

fn read_table(
    connection: &Connection,
    name: &'static str,
    since_usn: i32,
) -> Result<Table> {
    let columns = columns(connection, name)?;
    if columns.is_empty() {
        return Ok(Table {
            name,
            id: 0,
            modified: None,
            columns,
            rows: Vec::new(),
        });
    }
    let id = column_index(&columns, "id")?;
    let modified = columns.iter().position(|column| column == "mod");
    let sql = format!("SELECT * FROM {name} WHERE usn = -1 OR usn >= ?1");
    let mut statement = connection.prepare(&sql)?;
    let width = statement.column_count();
    let mut rows = statement.query(params![since_usn])?;
    let mut values = Vec::new();
    while let Some(row) = rows.next()? {
        let mut entry = Vec::with_capacity(width);
        for index in 0..width {
            entry.push(row.get::<_, Value>(index)?);
        }
        values.push(entry);
    }
    Ok(Table {
        name,
        id,
        modified,
        columns,
        rows: values,
    })
}

fn columns(connection: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement =
        connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = statement.query([])?;
    let mut names = Vec::new();
    while let Some(row) = rows.next()? {
        names.push(row.get::<_, String>(1)?);
    }
    Ok(names)
}

fn column_index(columns: &[String], name: &str) -> Result<usize> {
    columns
        .iter()
        .position(|column| column == name)
        .ok_or_else(|| {
            SyncError::Database(format!("collection has no {name} column"))
        })
}

fn merge_notes(
    connection: &Connection,
    table: &Table,
    deleted: &Deleted,
) -> Result<()> {
    let mut insert =
        connection.prepare(&insert_sql(table, "INSERT OR REPLACE"))?;
    for row in &table.rows {
        let gone = deleted.notes.contains(&integer_at(row, table.id)?);
        if !gone && is_newer(connection, table, row)? {
            insert.execute(params_from_iter(row.iter()))?;
        }
    }
    Ok(())
}

/// The other side deleting a card, or the note it belongs to, wins over a
/// local change, which keeps the merged collection free of orphaned cards.
fn merge_cards(
    connection: &Connection,
    table: &Table,
    deleted: &Deleted,
) -> Result<()> {
    let note = column_index(&table.columns, "nid")?;
    let mut insert =
        connection.prepare(&insert_sql(table, "INSERT OR REPLACE"))?;
    for row in &table.rows {
        if deleted.cards.contains(&integer_at(row, table.id)?) {
            continue;
        }
        let note_id = integer_at(row, note)?;
        if deleted.notes.contains(&note_id)
            || !exists(connection, "notes", note_id)?
        {
            continue;
        }
        if is_newer(connection, table, row)? {
            insert.execute(params_from_iter(row.iter()))?;
        }
    }
    Ok(())
}

fn merge_revlog(connection: &Connection, table: &Table) -> Result<()> {
    let card = column_index(&table.columns, "cid")?;
    let mut insert =
        connection.prepare(&insert_sql(table, "INSERT OR IGNORE"))?;
    for row in &table.rows {
        if exists(connection, "cards", integer_at(row, card)?)? {
            insert.execute(params_from_iter(row.iter()))?;
        }
    }
    Ok(())
}

/// Whether this row is later than the one the base collection already has.
///
/// A base collection that does not record a modification time, or that has no
/// such row, takes the local one.
fn is_newer(
    connection: &Connection,
    table: &Table,
    row: &[Value],
) -> Result<bool> {
    let Some(modified) = table.modified else {
        return Ok(true);
    };
    let id = integer_at(row, table.id)?;
    let Some(existing) = modification_time(connection, table.name, id)? else {
        return Ok(true);
    };
    Ok(integer_at(row, modified)? > existing)
}

fn modification_time(
    connection: &Connection,
    table: &str,
    id: i64,
) -> Result<Option<i64>> {
    let sql = format!("SELECT mod FROM {table} WHERE id = ?1");
    Ok(connection
        .query_row(&sql, params![id], |row| row.get(0))
        .optional()?)
}

fn exists(connection: &Connection, table: &str, id: i64) -> Result<bool> {
    let sql = format!("SELECT 1 FROM {table} WHERE id = ?1");
    let found = connection
        .query_row(&sql, params![id], |_| Ok(()))
        .optional()?;
    Ok(found.is_some())
}

fn integer_at(row: &[Value], index: usize) -> Result<i64> {
    match row.get(index) {
        Some(Value::Integer(value)) => Ok(*value),
        _ => Err(SyncError::Database(
            "collection row carries no integer id".to_owned(),
        )),
    }
}

fn insert_sql(table: &Table, prefix: &str) -> String {
    let placeholders = (1..=table.columns.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{prefix} INTO {} ({}) VALUES ({placeholders})",
        table.name,
        table.columns.join(", ")
    )
}

fn delete_card(connection: &Connection, id: i64) -> Result<()> {
    connection.execute("DELETE FROM revlog WHERE cid = ?1", params![id])?;
    connection.execute("DELETE FROM cards WHERE id = ?1", params![id])?;
    Ok(())
}

fn delete_note(connection: &Connection, id: i64) -> Result<()> {
    connection.execute(
        "DELETE FROM revlog WHERE cid IN (SELECT id FROM cards WHERE nid = ?1)",
        params![id],
    )?;
    connection.execute("DELETE FROM cards WHERE nid = ?1", params![id])?;
    connection.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    Ok(())
}
