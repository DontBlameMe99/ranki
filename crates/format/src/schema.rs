use std::fs;
use std::path::Path;

use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;
use serde_json::Value;
use serde_json::json;

use crate::FormatError;
use crate::error::db_error;
use crate::error::io_error;
use crate::error::json_error;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS col (
    id INTEGER PRIMARY KEY,
    crt INTEGER NOT NULL,
    mod INTEGER NOT NULL,
    scm INTEGER NOT NULL,
    ver INTEGER NOT NULL,
    dty INTEGER NOT NULL,
    usn INTEGER NOT NULL,
    ls INTEGER NOT NULL,
    conf TEXT NOT NULL,
    models TEXT NOT NULL,
    decks TEXT NOT NULL,
    dconf TEXT NOT NULL,
    tags TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY,
    guid TEXT NOT NULL,
    mid INTEGER NOT NULL,
    mod INTEGER NOT NULL,
    usn INTEGER NOT NULL,
    tags TEXT NOT NULL,
    flds TEXT NOT NULL,
    sfld INTEGER NOT NULL,
    csum INTEGER NOT NULL,
    flags INTEGER NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cards (
    id INTEGER PRIMARY KEY,
    nid INTEGER NOT NULL,
    did INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    mod INTEGER NOT NULL,
    usn INTEGER NOT NULL,
    type INTEGER NOT NULL,
    queue INTEGER NOT NULL,
    due INTEGER NOT NULL,
    ivl INTEGER NOT NULL,
    factor INTEGER NOT NULL,
    reps INTEGER NOT NULL,
    lapses INTEGER NOT NULL,
    left INTEGER NOT NULL,
    odue INTEGER NOT NULL,
    odid INTEGER NOT NULL,
    flags INTEGER NOT NULL,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS revlog (
    id INTEGER PRIMARY KEY,
    cid INTEGER NOT NULL,
    usn INTEGER NOT NULL,
    ease INTEGER NOT NULL,
    ivl INTEGER NOT NULL,
    lastIvl INTEGER NOT NULL,
    factor INTEGER NOT NULL,
    time INTEGER NOT NULL,
    type INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS graves (
    usn INTEGER NOT NULL,
    oid INTEGER NOT NULL,
    type INTEGER NOT NULL
);
";

const DEFERRED_INDEXES: &str = "
CREATE INDEX IF NOT EXISTS ix_notes_csum ON notes (csum);
CREATE INDEX IF NOT EXISTS ix_notes_usn ON notes (usn);
CREATE INDEX IF NOT EXISTS ix_cards_sched ON cards (did, queue, due);
CREATE INDEX IF NOT EXISTS ix_notes_guid ON notes (guid);
CREATE INDEX IF NOT EXISTS ix_cards_nid ON cards (nid);
CREATE INDEX IF NOT EXISTS ix_revlog_cid ON revlog (cid);
CREATE INDEX IF NOT EXISTS ix_cards_usn ON cards (usn);
CREATE INDEX IF NOT EXISTS ix_revlog_usn ON revlog (usn);
";

pub fn ensure_parent(path: &Path) -> Result<(), FormatError> {
    let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        return Ok(());
    };
    fs::create_dir_all(parent).map_err(io_error(format!(
        "cannot create directory {}",
        parent.display()
    )))
}

pub fn open_collection(path: &Path) -> Result<Connection, FormatError> {
    open_with_collations(path, rusqlite::OpenFlags::default())
}

pub fn open_collection_read_only(
    path: &Path,
) -> Result<Connection, FormatError> {
    open_with_collations(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
}

/// Opens an export snapshot: a temp file whose contents only matter
/// until the package is written, so journal and sync durability that
/// a real collection pays for would be pure cost here.
pub fn open_snapshot_collection(
    path: &Path,
) -> Result<Connection, FormatError> {
    let connection = open_collection(path)?;
    configure_snapshot_connection(&connection)?;
    Ok(connection)
}

pub fn configure_snapshot_connection(
    connection: &Connection,
) -> Result<(), FormatError> {
    connection
        .pragma_update(None, "journal_mode", "MEMORY")
        .map_err(db_error("cannot configure collection snapshot"))?;
    connection
        .pragma_update(None, "synchronous", "OFF")
        .map_err(db_error("cannot configure collection snapshot"))?;
    Ok(())
}

fn open_with_collations(
    path: &Path,
    flags: rusqlite::OpenFlags,
) -> Result<Connection, FormatError> {
    let connection = Connection::open_with_flags(path, flags).map_err(
        db_error(format!("cannot open collection {}", path.display())),
    )?;
    ranki_storage::register_collations(&connection).map_err(|error| {
        FormatError::with_source("cannot register collection collations", error)
    })?;
    Ok(connection)
}

#[cfg(test)]
pub fn open_or_create(
    path: &Path,
    crt: Option<i64>,
) -> Result<Connection, FormatError> {
    let connection = open_or_create_inner(path, crt, false)?;
    ensure_standard_indexes(&connection)?;
    Ok(connection)
}

pub fn open_or_create_for_import(
    path: &Path,
    crt: Option<i64>,
    fresh: bool,
) -> Result<Connection, FormatError> {
    let connection = open_or_create_inner(path, crt, fresh)?;
    register_import_functions(&connection)?;
    Ok(connection)
}

fn register_import_functions(
    connection: &Connection,
) -> Result<(), FormatError> {
    let flags =
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    connection
        .create_scalar_function("ranki_import_sfld", 2, flags, |ctx| {
            let fields: String = ctx.get(0)?;
            let index: i64 = ctx.get(1)?;
            Ok(import_sort_fields(&fields, index).0)
        })
        .map_err(db_error("cannot register imported sort field function"))?;
    connection
        .create_scalar_function("ranki_import_csum", 2, flags, |ctx| {
            let fields: String = ctx.get(0)?;
            let index: i64 = ctx.get(1)?;
            Ok(import_sort_fields(&fields, index).1)
        })
        .map_err(db_error("cannot register imported checksum function"))?;
    Ok(())
}

fn import_sort_fields(fields: &str, sort_index: i64) -> (String, i64) {
    let mut parts = fields.split('\u{001f}');
    let first = parts.next().unwrap_or_default();
    if sort_index == 0 {
        let (checksum, sort_field) =
            ranki_storage::checksum_and_sort_field(first);
        return (sort_field, checksum);
    }
    let checksum = ranki_storage::csum_value(ranki_storage::checksum(first));
    let skip = usize::try_from(sort_index).unwrap_or(0).saturating_sub(1);
    let sort_raw = parts.nth(skip).unwrap_or_default();
    (ranki_storage::stripped_field(sort_raw, true), checksum)
}

fn open_or_create_inner(
    path: &Path,
    crt: Option<i64>,
    fresh: bool,
) -> Result<Connection, FormatError> {
    let mut connection = open_collection(path)?;
    if fresh {
        connection
            .pragma_update(None, "journal_mode", "MEMORY")
            .map_err(db_error("cannot configure collection journal"))?;
        connection
            .pragma_update(None, "synchronous", "OFF")
            .map_err(db_error("cannot configure collection synchronization"))?;
    } else {
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(db_error("cannot configure collection journal"))?;
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(db_error("cannot configure collection synchronization"))?;
    }
    let transaction = connection
        .transaction()
        .map_err(db_error("cannot initialize collection schema"))?;
    transaction
        .execute_batch(SCHEMA)
        .map_err(db_error("cannot initialize collection schema"))?;
    let count: i64 = transaction
        .query_row("SELECT COUNT(*) FROM col", [], |row| row.get(0))
        .map_err(db_error("cannot read collection metadata"))?;
    if count == 0 {
        insert_default_col(&transaction, crt)?;
    }
    transaction
        .commit()
        .map_err(db_error("cannot commit collection schema"))?;
    Ok(connection)
}

pub fn ensure_standard_indexes(
    connection: &Connection,
) -> Result<(), FormatError> {
    connection
        .execute_batch(DEFERRED_INDEXES)
        .map_err(db_error("cannot create collection indexes"))
}

fn insert_default_col(
    connection: &Connection,
    crt: Option<i64>,
) -> Result<(), FormatError> {
    let creation_time = crt.map_or_else(current_time, Ok)?;
    connection
        .execute(
            "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
             VALUES (1, ?1, 0, 0, 11, 0, 0, 0, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                creation_time,
                encode_json(&ranki_storage::schema11_default_conf(Some(0)))?,
                encode_json(&default_models())?,
                encode_json(&default_decks())?,
                encode_json(&ranki_storage::schema11_default_deck_config(0))?,
                encode_json(&Value::Object(serde_json::Map::new()))?,
            ],
        )
        .map_err(db_error("cannot create collection metadata"))?;
    Ok(())
}

pub fn current_time() -> Result<i64, FormatError> {
    ranki_model::now_secs().map_err(|clock_error| match clock_error {
        ranki_model::ClockError::BeforeEpoch(error) => {
            FormatError::with_source("cannot read system clock", error)
        }
        ranki_model::ClockError::OutOfRange => {
            FormatError::new("system clock out of range")
        }
    })
}

pub fn encode_json(value: &Value) -> Result<String, FormatError> {
    serde_json::to_string(value)
        .map_err(json_error("cannot encode collection JSON"))
}

fn default_models() -> Value {
    let mut models = ranki_storage::stock_models();
    for (model, id) in models.iter_mut().zip(1_i64..) {
        model.id = id;
    }
    ranki_storage::models_to_json(&models)
}

fn default_decks() -> Value {
    let deck = json!({
        "id": 1,
        "name": "Default",
        "mod": 0,
        "usn": 0,
        "conf": 1,
        "desc": "",
        "dyn": 0,
        "collapsed": false,
        "browserCollapsed": false,
        "lrnToday": [0, 0],
        "revToday": [0, 0],
        "newToday": [0, 0],
        "timeToday": [0, 0],
        "extendNew": 0,
        "extendRev": 0,
    });
    let mut decks = serde_json::Map::new();
    decks.insert("1".to_owned(), deck);
    Value::Object(decks)
}
