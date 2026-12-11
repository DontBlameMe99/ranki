//! Replaying one copy's pending changes onto the other copy.
//!
//! A merge runs when both copies changed since the last sync. The copy whose
//! structure moved (or the download, when neither side provably moved it) is
//! the base, so what that side deleted stays deleted, and the rows the other
//! side changed since the last sync are replayed onto it.
//!
//! A row both copies changed keeps the later modification time, and a tie
//! keeps the replayed one. A row only the replayed side changed keeps that
//! row whatever the clocks say, which is why the base row's sync number
//! decides whether the two edits compete at all.
use std::collections::{HashMap, HashSet};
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
    /// Field names per note type in the file the rows came from, so a
    /// replayed note's text can land in the base layout's slots by name.
    models: HashMap<i64, Vec<String>>,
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
    decks: HashSet<i64>,
    models: HashMap<i64, Vec<String>>,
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
    Ok(Pending {
        notes: read_table(&connection, "notes", since_usn)?,
        cards: read_table(&connection, "cards", since_usn)?,
        revlog: read_table(&connection, "revlog", since_usn)?,
        graves,
        models: model_layouts(&connection)?,
    })
}

/// Replays the pending rows onto the collection at `merge.path` and stamps
/// it for upload. A replay the base cannot take (a note type it lacks, a
/// field layout it cannot map) returns [`SyncError::Conflict`] so the caller
/// asks instead of uploading a merged copy with dangling references.
pub fn apply(merge: &Merge<'_>) -> Result<()> {
    let mut connection = open(merge.path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let deleted = recent_graves(&connection, merge.since_usn)?;
    let transaction = connection.transaction()?;
    let replay = Replay {
        connection: &transaction,
        deleted: &deleted,
        decks: base_deck_ids(&transaction)?,
        models: model_layouts(&transaction)?,
        since_usn: merge.since_usn,
        usn: merge.stamps.usn,
    };
    for (id, kind) in &merge.pending.graves {
        drop_grave(replay.connection, (*id, *kind))?;
    }
    merge_notes(&replay, &merge.pending.notes, &merge.pending.models)?;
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

/// Applies one local deletion to the base collection and keeps its marker,
/// so the other side learns about it from the merged collection.
///
/// A deck deletion removes the deck subtree and the cards in it, matching
/// what deleting the deck does on either client. Cards the base holds only
/// as filtered guests keep their home deck and lose the guest link. A grave
/// kind this merge does not know is carried through unchanged, so it still
/// reaches every other copy.
fn drop_grave(connection: &Connection, (id, kind): (i64, i64)) -> Result<()> {
    match kind {
        NOTE_GRAVE => delete_note(connection, id)?,
        CARD_GRAVE => delete_card(connection, id)?,
        DECK_GRAVE => delete_deck(connection, id)?,
        _ => {}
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
    let mut statement = connection
        .prepare("SELECT oid, type FROM graves WHERE usn = -1 OR usn > ?1")?;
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

/// Replays the changed notes onto the base. A note whose text the base
/// layout cannot hold by field name refuses the whole merge.
fn merge_notes(
    replay: &Replay<'_>,
    table: &Table,
    source_models: &HashMap<i64, Vec<String>>,
) -> Result<()> {
    let Some((indexes, sql)) = insert_plan(replay.connection, table, true)?
    else {
        return Ok(());
    };
    let mut insert = replay.connection.prepare(&sql)?;
    for row in &table.rows {
        if replay.deleted.notes.contains(&integer_at(row, table.id)?) {
            continue;
        }
        if is_newer(replay, table, row)? {
            let owned = remap_fields(replay, source_models, table, row)?;
            let labelled = with_usn(&owned, table.usn, replay.usn);
            insert.execute(params_from_iter(
                project(&labelled, &indexes).iter(),
            ))?;
        }
    }
    Ok(())
}

/// The row to write for one replayed note, with its field text moved onto
/// the base note type's layout by field name.
///
/// Field counts alone do not prove text lands in the right slots. When the
/// two layouts differ, each base field takes the source slot of the same
/// name, fields the base dropped lose their text with the field, and new
/// base fields start empty. A layout that cannot be mapped by name (the
/// base lacks the note type, the source layout is unreadable, or a name
/// repeats) refuses the merge. When neither side's layouts can be read,
/// the row goes as written, matching collections whose structure predates
/// readable layouts.
#[expect(
    clippy::too_many_arguments,
    reason = "one note needs its row and both layouts together"
)]
fn remap_fields(
    replay: &Replay<'_>,
    source_models: &HashMap<i64, Vec<String>>,
    table: &Table,
    row: &[Value],
) -> Result<Vec<Value>> {
    if replay.models.is_empty() || source_models.is_empty() {
        return Ok(row.to_vec());
    }
    let mid = column_index(&table.columns, "mid")?;
    let flds = column_index(&table.columns, "flds")?;
    let model = integer_at(row, mid)?;
    let Some(base_layout) = replay.models.get(&model) else {
        return Err(SyncError::Conflict(format!(
            "a changed note uses note type {model} the other collection does not have"
        )));
    };
    let Some(source_layout) = source_models.get(&model) else {
        return Err(SyncError::Conflict(format!(
            "a changed note's note type {model} layout cannot be read"
        )));
    };
    if source_layout == base_layout {
        return Ok(row.to_vec());
    }
    if has_duplicates(source_layout) || has_duplicates(base_layout) {
        return Err(SyncError::Conflict(format!(
            "note type {model} has repeated field names in one collection, so changed notes cannot be mapped by name"
        )));
    }
    let Some(Value::Text(text)) = row.get(flds) else {
        return Err(SyncError::Conflict(
            "a changed note carries no field text".to_owned(),
        ));
    };
    let slots = text.split('\u{1f}').collect::<Vec<_>>();
    if slots.len() != source_layout.len() {
        return Err(SyncError::Conflict(format!(
            "a changed note has {} fields but its note type in its own collection has {}",
            slots.len(),
            source_layout.len()
        )));
    }
    let remapped = base_layout
        .iter()
        .map(|name| {
            source_layout
                .iter()
                .position(|source| source == name)
                .map_or("", |index| {
                    slots.get(index).copied().unwrap_or_default()
                })
        })
        .collect::<Vec<_>>();
    let mut owned = row.to_vec();
    if let Some(slot) = owned.get_mut(flds) {
        *slot = Value::Text(remapped.join("\u{1f}"));
    }
    if let Some(at) = table.columns.iter().position(|column| column == "sfld")
        && let Some(slot) = owned.get_mut(at)
    {
        *slot = Value::Text(
            remapped
                .first()
                .copied()
                .unwrap_or_default()
                .chars()
                .take(256)
                .collect(),
        );
    }
    Ok(owned)
}

fn has_duplicates(names: &[String]) -> bool {
    let mut seen = HashSet::new();
    names.iter().any(|name| !seen.insert(name))
}

/// The other side deleting a card, or the note it belongs to, wins over a
/// local change, which keeps the merged collection free of orphaned cards.
/// Note and card rows decide independently, so a review lands even when
/// the note's text loses to a newer edit on the base side. A card whose
/// deck the base does not have is skipped unless it is a filtered guest
/// whose home deck survives, in which case it goes home. A guest link to
/// a missing filtered deck is cleared.
#[expect(clippy::excessive_nesting, reason = "the row guards read in order")]
fn merge_cards(replay: &Replay<'_>, table: &Table) -> Result<()> {
    let note = column_index(&table.columns, "nid")?;
    let did = table.columns.iter().position(|column| column == "did");
    let odid = table.columns.iter().position(|column| column == "odid");
    let Some((indexes, sql)) = insert_plan(replay.connection, table, true)?
    else {
        return Ok(());
    };
    let mut insert = replay.connection.prepare(&sql)?;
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
        let mut owned = row.clone();
        if let Some(at) = did
            && !replay.decks.contains(&integer_at(row, at)?)
        {
            let Some(home) = odid
                .and_then(|index| integer_opt(row, index))
                .filter(|home| *home != 0 && replay.decks.contains(home))
            else {
                continue;
            };
            restore_guest(&table.columns, &mut owned, at, home);
        }
        if let Some(at) = odid
            && integer_at(row, at)? != 0
            && !replay.decks.contains(&integer_at(row, at)?)
            && let Some(slot) = owned.get_mut(at)
        {
            *slot = Value::Integer(0);
        }
        if is_newer(replay, table, row)? {
            let labelled = with_usn(&owned, table.usn, replay.usn);
            insert.execute(params_from_iter(
                project(&labelled, &indexes).iter(),
            ))?;
        }
    }
    Ok(())
}

/// Sends a filtered guest card home, following the same field rules as
/// emptying a filtered deck locally: the home deck becomes current, the
/// saved due date comes back, and the queue is restored from the card
/// type. Columns the row lacks keep their absence.
#[expect(
    clippy::too_many_arguments,
    reason = "one guest card needs its row, its deck column, and its home deck together"
)]
fn restore_guest(
    columns: &[String],
    owned: &mut [Value],
    did_at: usize,
    home: i64,
) {
    let odue = column_integer(columns, owned, "odue").unwrap_or_default();
    let due = column_integer(columns, owned, "due").unwrap_or_default();
    let effective_due = if odue != 0 { odue } else { due };
    set_column(columns, owned, "due", effective_due);
    set_column(columns, owned, "odue", 0);
    set_column(columns, owned, "odid", 0);
    if let Some(slot) = owned.get_mut(did_at) {
        *slot = Value::Integer(home);
    }
    let card_type = column_integer(columns, owned, "type").unwrap_or_default();
    let queue = column_integer(columns, owned, "queue").unwrap_or_default();
    set_column(
        columns,
        owned,
        "queue",
        guest_queue(card_type, effective_due, queue),
    );
}

const fn guest_queue(card_type: i64, due: i64, queue: i64) -> i64 {
    if queue < 0 {
        return queue;
    }
    match card_type {
        0 => 0,
        2 => 2,
        1 | 3 => {
            if due > 1_000_000_000 {
                1
            } else {
                3
            }
        }
        _ => queue,
    }
}

fn integer_opt(row: &[Value], at: usize) -> Option<i64> {
    match row.get(at) {
        Some(Value::Integer(value)) => Some(*value),
        _ => None,
    }
}

fn column_integer(
    columns: &[String],
    row: &[Value],
    name: &str,
) -> Option<i64> {
    let at = columns.iter().position(|column| column == name)?;
    integer_opt(row, at)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one column write needs its row and value together"
)]
fn set_column(columns: &[String], owned: &mut [Value], name: &str, value: i64) {
    if let Some(at) = columns.iter().position(|column| column == name)
        && let Some(slot) = owned.get_mut(at)
    {
        *slot = Value::Integer(value);
    }
}

fn merge_revlog(replay: &Replay<'_>, table: &Table) -> Result<()> {
    let card = column_index(&table.columns, "cid")?;
    let Some((indexes, sql)) = insert_plan(replay.connection, table, false)?
    else {
        return Ok(());
    };
    let mut insert = replay.connection.prepare(&sql)?;
    for row in &table.rows {
        if exists(replay.connection, "cards", integer_at(row, card)?)? {
            let labelled = with_usn(row, table.usn, replay.usn);
            insert.execute(params_from_iter(
                project(&labelled, &indexes).iter(),
            ))?;
        }
    }
    Ok(())
}

/// Whether this row replaces the one the base already has.
///
/// A base row that has not moved since the last sync means only the
/// replayed side changed it, so the replayed row wins even when its clock
/// runs behind. A base row carrying the pending marker or a newer sync
/// number moved too, so both edits compete and the later modification
/// time wins, with a tie keeping the replayed row. Modification times are
/// compared by magnitude first because writers stamp seconds in some
/// tables and milliseconds in others, and the two scales never overlap
/// at current epoch values.
fn is_newer(replay: &Replay<'_>, table: &Table, row: &[Value]) -> Result<bool> {
    let Some(modified) = table.modified else {
        return Err(SyncError::Conflict(format!(
            "{} rows carry no modification time to compare",
            table.name
        )));
    };
    let id = integer_at(row, table.id)?;
    let Some(base) = base_row(replay.connection, table.name, id)? else {
        return Ok(true);
    };
    if base.usn >= 0 && base.usn <= replay.since_usn {
        return Ok(true);
    }
    Ok(normalize_mod(integer_at(row, modified)?)
        >= normalize_mod(base.modified))
}

/// One modification time on a common scale: millisecond stamps count in
/// seconds for the comparison.
#[expect(
    clippy::integer_division,
    reason = "the millisecond scale converts by dropping the last three digits"
)]
const fn normalize_mod(modified: i64) -> i64 {
    if modified >= 100_000_000_000 {
        modified / 1_000
    } else {
        modified
    }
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

/// Column indexes into a pending row, and the insert over just them.
type InsertPlan = (Vec<usize>, String);

/// The column indexes of the pending table the base also has, and the
/// insert over just those columns. The two files can come from different
/// schema versions, so replaying a column the base lacks would fail the
/// whole merge. An upsert updates only the intersected columns on
/// conflict, so values in base-only columns survive a replaced row. A
/// base table with none of the pending columns, or without the primary
/// key, refuses the merge instead.
fn insert_plan(
    connection: &Connection,
    table: &Table,
    upsert: bool,
) -> Result<Option<InsertPlan>> {
    if table.rows.is_empty() {
        return Ok(None);
    }
    let base = columns(connection, table.name)?;
    if base.is_empty() {
        return Err(SyncError::Conflict(format!(
            "the other collection has no {} table to merge into",
            table.name
        )));
    }
    let indexes = table
        .columns
        .iter()
        .enumerate()
        .filter(|(_, name)| base.contains(name))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if !indexes.contains(&table.id) {
        return Err(SyncError::Conflict(format!(
            "the other collection's {} table has no id column to merge on",
            table.name
        )));
    }
    let names = indexes
        .iter()
        .map(|index| table.columns.get(*index).map_or("", String::as_str))
        .collect::<Vec<_>>();
    let placeholders = (1..=names.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let columns = names.join(", ");
    let sql = if upsert {
        let updates = names
            .iter()
            .filter(|name| **name != "id")
            .map(|name| format!("{name} = excluded.{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        if updates.is_empty() {
            format!(
                "INSERT INTO {} ({columns}) VALUES ({placeholders}) ON CONFLICT(id) DO NOTHING",
                table.name
            )
        } else {
            format!(
                "INSERT INTO {} ({columns}) VALUES ({placeholders}) \
                 ON CONFLICT(id) DO UPDATE SET {updates}",
                table.name
            )
        }
    } else {
        format!(
            "INSERT OR IGNORE INTO {} ({columns}) VALUES ({placeholders})",
            table.name
        )
    };
    Ok(Some((indexes, sql)))
}

/// The values of one row at the planned column indexes.
fn project(row: &[Value], indexes: &[usize]) -> Vec<Value> {
    indexes
        .iter()
        .map(|index| row.get(*index).cloned().unwrap_or(Value::Null))
        .collect()
}

/// Deck ids the base collection has, from its decks table when it keeps
/// one and from its decks JSON otherwise. The default deck always counts
/// as present, since an empty decks object still has it.
fn base_deck_ids(connection: &Connection) -> Result<HashSet<i64>> {
    let mut decks = HashSet::from([1]);
    for (id, _) in base_decks(connection)? {
        decks.insert(id);
    }
    Ok(decks)
}

/// Every deck id and name the base holds, from whichever layout it uses.
fn base_decks(connection: &Connection) -> Result<Vec<(i64, String)>> {
    if !columns(connection, "decks")?.is_empty() {
        let mut statement = connection.prepare("SELECT id, name FROM decks")?;
        let mut rows = statement.query([])?;
        let mut decks = Vec::new();
        while let Some(row) = rows.next()? {
            decks.push((
                row.get(0)?,
                row.get::<_, Value>(1)
                    .map_or_else(|_| String::new(), value_text),
            ));
        }
        if !decks.is_empty() {
            return Ok(decks);
        }
    }
    let text: Option<String> = connection
        .query_row("SELECT decks FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()?;
    let Some(raw) = text else {
        return Ok(Vec::new());
    };
    let Ok(serde_json::Value::Object(object)) = serde_json::from_str(&raw)
    else {
        return Ok(Vec::new());
    };
    let mut decks = Vec::new();
    for (key, value) in &object {
        if let Ok(id) = key.parse::<i64>() {
            let name = value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            decks.push((id, name));
        }
    }
    Ok(decks)
}

fn value_text(value: Value) -> String {
    if let Value::Text(text) = value {
        text
    } else {
        String::new()
    }
}

/// Note type ids with their field names in order, from the fields table
/// when the collection keeps one and from its models JSON otherwise. A
/// note type whose layout cannot be read is absent from the map, and a
/// collection with no readable layouts stands the mapping check down.
fn model_layouts(connection: &Connection) -> Result<HashMap<i64, Vec<String>>> {
    if !columns(connection, "fields")?.is_empty() {
        let mut statement = connection
            .prepare("SELECT ntid, name FROM fields ORDER BY ntid, ord")?;
        let mut rows = statement.query([])?;
        let mut models: HashMap<i64, Vec<String>> = HashMap::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let name = row
                .get::<_, Value>(1)
                .map_or_else(|_| String::new(), value_text);
            models.entry(id).or_default().push(name);
        }
        if !models.is_empty() {
            return Ok(models);
        }
    }
    let text: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()?;
    let Some(raw) = text else {
        return Ok(HashMap::new());
    };
    let Ok(serde_json::Value::Object(object)) = serde_json::from_str(&raw)
    else {
        return Ok(HashMap::new());
    };
    let mut models = HashMap::new();
    for (key, value) in &object {
        let Ok(id) = key.parse::<i64>() else {
            continue;
        };
        let Some(fields) =
            value.get("flds").and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        let names = fields
            .iter()
            .map(|field| {
                field
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        models.insert(id, names);
    }
    Ok(models)
}

/// Removes one deck subtree from the base, with the cards in it and the
/// notes left cardless, and graves for the copies other clients still
/// hold. Filtered guests of the removed decks keep their home deck.
fn delete_deck(connection: &Connection, id: i64) -> Result<()> {
    let decks = base_decks(connection)?;
    let Some((_, root_name)) = decks.iter().find(|(deck, _)| *deck == id)
    else {
        return Ok(());
    };
    let prefix = format!("{root_name}::");
    let subtree = decks
        .iter()
        .filter(|(_, name)| *name == *root_name || name.starts_with(&prefix))
        .map(|(deck, _)| *deck)
        .collect::<Vec<_>>();
    if subtree.is_empty() {
        return Ok(());
    }
    return_guests(connection, &subtree)?;
    let mut card_ids = Vec::new();
    let mut note_ids = Vec::new();
    for chunk in subtree.chunks(500) {
        let list = placeholders(1, chunk.len());
        let mut statement = connection.prepare(&format!(
            "SELECT id, nid FROM cards WHERE did IN ({list})"
        ))?;
        let mut rows = statement.query(params_from_iter(chunk.iter()))?;
        while let Some(row) = rows.next()? {
            card_ids.push(row.get::<_, i64>(0)?);
            note_ids.push(row.get::<_, i64>(1)?);
        }
    }
    if !card_ids.is_empty() {
        for chunk in card_ids.chunks(500) {
            let card_list = placeholders(1, chunk.len());
            connection.execute(
                &format!("DELETE FROM revlog WHERE cid IN ({card_list})"),
                params_from_iter(chunk.iter()),
            )?;
            connection.execute(
                &format!("DELETE FROM cards WHERE id IN ({card_list})"),
                params_from_iter(chunk.iter()),
            )?;
        }
        let orphans = orphan_notes(connection, &note_ids)?;
        for note in &orphans {
            delete_note(connection, *note)?;
        }
        record_graves(connection, &card_ids, &orphans)?;
    }
    let card_columns = columns(connection, "cards")?;
    if card_columns.iter().any(|name| name == "odid") {
        let set = if card_columns.iter().any(|name| name == "usn") {
            "odid = 0, usn = -1"
        } else {
            "odid = 0"
        };
        for chunk in subtree.chunks(500) {
            let list = placeholders(1, chunk.len());
            connection.execute(
                &format!("UPDATE cards SET {set} WHERE odid IN ({list})"),
                params_from_iter(chunk.iter()),
            )?;
        }
    }
    remove_decks(connection, &subtree)
}

/// Guests of a filtered deck in the subtree go home first, like a local
/// filtered deck deletion. Guests whose home is also in the subtree land
/// back in it, and the caller's selection still takes them with their
/// deck.
fn return_guests(connection: &Connection, subtree: &[i64]) -> Result<()> {
    let guest_columns = columns(connection, "cards")?;
    if !["odid", "odue", "type", "queue", "due", "usn"]
        .iter()
        .all(|name| guest_columns.iter().any(|column| column == name))
    {
        return Ok(());
    }
    for chunk in subtree.chunks(500) {
        let list = placeholders(1, chunk.len());
        connection.execute(
            &format!(
                "UPDATE cards SET \
                 queue = CASE WHEN queue < 0 THEN queue WHEN type = 0 THEN 0 WHEN type = 2 THEN 2 \
                 WHEN type IN (1, 3) AND (CASE WHEN odue != 0 THEN odue ELSE due END) > 1000000000 THEN 1 \
                 WHEN type IN (1, 3) THEN 3 ELSE queue END, \
                 due = CASE WHEN odue != 0 THEN odue ELSE due END, \
                 did = odid, odid = 0, odue = 0, usn = -1 \
                 WHERE did IN ({list}) AND odid != 0"
            ),
            params_from_iter(chunk.iter()),
        )?;
    }
    Ok(())
}
/// Notes that lost their last card when `note_ids` cards were deleted.
fn orphan_notes(connection: &Connection, note_ids: &[i64]) -> Result<Vec<i64>> {
    let mut distinct = note_ids.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.is_empty() {
        return Ok(Vec::new());
    }
    let mut orphans = Vec::new();
    for chunk in distinct.chunks(500) {
        let list = placeholders(1, chunk.len());
        let mut statement = connection.prepare(&format!(
            "SELECT id FROM notes WHERE id IN ({list}) \
             AND NOT EXISTS (SELECT 1 FROM cards WHERE nid = notes.id)"
        ))?;
        let mut rows = statement.query(params_from_iter(chunk.iter()))?;
        while let Some(row) = rows.next()? {
            orphans.push(row.get(0)?);
        }
    }
    Ok(orphans)
}

/// Pending markers for cards and notes a deck deletion took out of the
/// base, so clients that pull only changes learn about them too.
fn record_graves(
    connection: &Connection,
    card_ids: &[i64],
    note_ids: &[i64],
) -> Result<()> {
    if columns(connection, "graves")?.is_empty() {
        return Ok(());
    }
    let mut insert = connection
        .prepare("INSERT INTO graves (oid, type, usn) VALUES (?1, ?2, -1)")?;
    for id in card_ids {
        insert.execute(params![id, CARD_GRAVE])?;
    }
    for id in note_ids {
        insert.execute(params![id, NOTE_GRAVE])?;
    }
    Ok(())
}

/// Takes deck entries out of whichever layout the base keeps.
fn remove_decks(connection: &Connection, subtree: &[i64]) -> Result<()> {
    let in_table = !columns(connection, "decks")?.is_empty()
        && connection
            .query_row("SELECT count(*) FROM decks", [], |row| {
                row.get::<_, i64>(0)
            })
            .is_ok_and(|count| count > 0);
    if in_table {
        for chunk in subtree.chunks(500) {
            let list = placeholders(1, chunk.len());
            connection.execute(
                &format!("DELETE FROM decks WHERE id IN ({list})"),
                params_from_iter(chunk.iter()),
            )?;
        }
        return Ok(());
    }
    let text: Option<String> = connection
        .query_row("SELECT decks FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()?;
    let Some(raw) = text else {
        return Ok(());
    };
    let serde_json::Value::Object(mut object) =
        serde_json::from_str(&raw).unwrap_or_default()
    else {
        return Ok(());
    };
    for id in subtree {
        object.remove(&id.to_string());
    }
    let kept = serde_json::Value::Object(object).to_string();
    connection
        .execute("UPDATE col SET decks = ?1 WHERE id = 1", params![kept])?;
    Ok(())
}

fn placeholders(start: usize, count: usize) -> String {
    (start..start.saturating_add(count))
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ")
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
