//! Replaying one copy's pending changes onto a downloaded collection.
//!
//! A merge runs when both copies changed since the last sync while their
//! structure stamps still match, so neither side added a field, template, deck
//! or preset the other has not seen. The downloaded collection is the base, so
//! what the other side deleted stays deleted, and the rows this copy changed
//! since the last sync are replayed onto it.
//!
//! A row both copies changed keeps the later modification time, and a tie keeps
//! the local one. A row only this copy changed keeps the local one whatever the
//! clocks say, which is why the base row's sync number decides whether the two
//! edits compete at all.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, params, params_from_iter,
};

use crate::client::UploadStamps;
use crate::client::checkpoint;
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
    usn: Option<usize>,
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
}

/// What a replay writes with: the base, the deletions it honours, and the USN
/// its rows carry for the upload.
struct Replay<'a> {
    connection: &'a Connection,
    deleted: &'a Deleted,
    since_usn: i32,
    usn: i32,
}

/// The row the download already has, as far as the merge compares it.
struct BaseRow {
    modified: i64,
    usn: i32,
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
    let transaction = connection.transaction()?;
    let replay = Replay {
        connection: &transaction,
        deleted: &deleted,
        since_usn: merge.since_usn,
        usn: merge.stamps.usn,
    };
    for (id, kind) in &merge.pending.graves {
        drop_grave(replay.connection, (*id, *kind))?;
    }
    merge_notes(&replay, &merge.pending.notes)?;
    merge_cards(&replay, &merge.pending.cards)?;
    merge_revlog(&replay, &merge.pending.revlog)?;
    stamp_for_upload(&transaction, merge.stamps)?;
    transaction.commit()?;
    checkpoint(&connection)?;
    Ok(())
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, flags)?;
    register_collations(&connection)?;
    Ok(connection)
}

/// Applies one local deletion to the download and keeps its marker, so the
/// other side learns about it from the merged collection.
///
/// A deck is not a row, so its deletion is not replayed: the caller refuses the
/// merge before this runs when one is pending.
fn drop_grave(connection: &Connection, (id, kind): (i64, i64)) -> Result<()> {
    match kind {
        NOTE_GRAVE => delete_note(connection, id)?,
        CARD_GRAVE => delete_card(connection, id)?,
        _ => return Ok(()),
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
        .prepare("SELECT oid, type FROM graves WHERE usn = -1 OR usn > ?1")?;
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
        connection.prepare("SELECT oid, type FROM graves WHERE usn > ?1")?;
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
            usn: None,
            columns,
            rows: Vec::new(),
        });
    }
    let id = column_index(&columns, "id")?;
    let modified = columns.iter().position(|column| column == "mod");
    let usn = columns.iter().position(|column| column == "usn");
    let sql = format!("SELECT * FROM {name} WHERE usn = -1 OR usn > ?1");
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
        usn,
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

fn merge_notes(replay: &Replay<'_>, table: &Table) -> Result<()> {
    let mut insert = replay
        .connection
        .prepare(&insert_sql(table, "INSERT OR REPLACE"))?;
    for row in &table.rows {
        let gone = replay.deleted.notes.contains(&integer_at(row, table.id)?);
        if !gone && is_newer(replay, table, row)? {
            let labelled = with_usn(row, table.usn, replay.usn);
            insert.execute(params_from_iter(labelled.iter()))?;
        }
    }
    Ok(())
}

/// The other side deleting a card, or the note it belongs to, wins over a
/// local change, which keeps the merged collection free of orphaned cards.
fn merge_cards(replay: &Replay<'_>, table: &Table) -> Result<()> {
    let note = column_index(&table.columns, "nid")?;
    let mut insert = replay
        .connection
        .prepare(&insert_sql(table, "INSERT OR REPLACE"))?;
    for row in &table.rows {
        if replay.deleted.cards.contains(&integer_at(row, table.id)?) {
            continue;
        }
        let note_id = integer_at(row, note)?;
        if replay.deleted.notes.contains(&note_id)
            || !exists(replay.connection, "notes", note_id)?
        {
            continue;
        }
        if is_newer(replay, table, row)? {
            let labelled = with_usn(row, table.usn, replay.usn);
            insert.execute(params_from_iter(labelled.iter()))?;
        }
    }
    Ok(())
}

fn merge_revlog(replay: &Replay<'_>, table: &Table) -> Result<()> {
    let card = column_index(&table.columns, "cid")?;
    let mut insert = replay
        .connection
        .prepare(&insert_sql(table, "INSERT OR IGNORE"))?;
    for row in &table.rows {
        if exists(replay.connection, "cards", integer_at(row, card)?)? {
            let labelled = with_usn(row, table.usn, replay.usn);
            insert.execute(params_from_iter(labelled.iter()))?;
        }
    }
    Ok(())
}

/// Whether this row replaces the one the download already has.
///
/// A base row that has not moved since the last sync means only this copy
/// changed it, so the local row wins even when its clock runs behind. When both
/// copies changed the row, the later modification time wins and a tie keeps the
/// local one.
fn is_newer(replay: &Replay<'_>, table: &Table, row: &[Value]) -> Result<bool> {
    let (Some(modified), Some(_)) = (table.modified, table.usn) else {
        return Ok(true);
    };
    let id = integer_at(row, table.id)?;
    let Some(base) = base_row(replay.connection, table.name, id)? else {
        return Ok(true);
    };
    if base.usn <= replay.since_usn {
        return Ok(true);
    }
    Ok(integer_at(row, modified)? >= base.modified)
}

fn base_row(
    connection: &Connection,
    table: &str,
    id: i64,
) -> Result<Option<BaseRow>> {
    let sql = format!("SELECT mod, usn FROM {table} WHERE id = ?1");
    Ok(connection
        .query_row(&sql, params![id], |row| {
            Ok(BaseRow {
                modified: row.get(0)?,
                usn: row.get(1)?,
            })
        })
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

/// A replayed row is labelled with the upload's USN, so a client that pulls only
/// changes sees it whatever number the row carried here.
fn with_usn(row: &[Value], at: Option<usize>, usn: i32) -> Vec<Value> {
    let mut copy = row.to_vec();
    if let Some(slot) = at.and_then(|index| copy.get_mut(index)) {
        *slot = Value::Integer(i64::from(usn));
    }
    copy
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
