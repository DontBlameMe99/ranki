use std::fs;
use std::path::Path;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use rusqlite::Connection;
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
CREATE INDEX IF NOT EXISTS ix_notes_guid ON notes (guid);
CREATE INDEX IF NOT EXISTS ix_cards_nid ON cards (nid);
CREATE INDEX IF NOT EXISTS ix_revlog_cid ON revlog (cid);
";

const DEFERRED_INDEXES: &str = "
CREATE INDEX IF NOT EXISTS ix_notes_csum ON notes (csum);
CREATE INDEX IF NOT EXISTS ix_notes_usn ON notes (usn);
CREATE INDEX IF NOT EXISTS ix_cards_sched ON cards (did, queue, due);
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

/// Opens a collection or package file with Anki's collations registered.
///
/// Anki stores note type, field and template names with `COLLATE unicase` and
/// a unique index on those columns. SQLite needs the collation before it can
/// plan any statement against those tables, so every connection to a
/// collection or package file registers it first.
pub fn open_collection(path: &Path) -> Result<Connection, FormatError> {
    open_with_collations(path, rusqlite::OpenFlags::default())
}

/// Opens a collection or package file read-only with Anki's collations
/// registered.
pub fn open_collection_read_only(
    path: &Path,
) -> Result<Connection, FormatError> {
    open_with_collations(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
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

/// Opens a collection, creating its schema and `col` row when needed.
/// Import callers pass the source collection's creation time. A standalone
/// collection gets the current Unix time.
#[cfg(test)]
pub fn open_or_create(
    path: &Path,
    crt: Option<i64>,
) -> Result<Connection, FormatError> {
    open_or_create_inner(path, crt, true)
}

pub fn open_or_create_for_import(
    path: &Path,
    crt: Option<i64>,
) -> Result<Connection, FormatError> {
    open_or_create_inner(path, crt, false)
}

fn open_or_create_inner(
    path: &Path,
    crt: Option<i64>,
    standard_indexes: bool,
) -> Result<Connection, FormatError> {
    let mut connection = open_collection(path)?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(db_error("cannot configure collection journal"))?;
    connection
        .pragma_update(None, "synchronous", "NORMAL")
        .map_err(db_error("cannot configure collection synchronization"))?;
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
    if standard_indexes {
        ensure_standard_indexes(&connection)?;
    }
    Ok(connection)
}

/// Adds indexes after bulk imports so row inserts do not maintain them.
///
/// # Errors
///
/// Returns an error when SQLite cannot create an index.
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
    let elapsed =
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| {
                FormatError::with_source("cannot read system clock", error)
            })?;
    i64::try_from(elapsed.as_secs())
        .map_err(|_| FormatError::new("system clock out of range"))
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

#[cfg(test)]
mod tests {
    use super::{
        ensure_standard_indexes, open_collection, open_or_create,
        open_or_create_for_import,
    };

    #[test]
    fn created_collections_use_integer_sort_field_and_shared_defaults() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let connection =
            open_or_create(&path, Some(1_700_000_000)).expect("create");
        let affinity: String = connection
            .prepare("PRAGMA table_info(notes)")
            .expect("prepare")
            .query_map([], |row| {
                Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })
            .expect("query")
            .filter_map(Result::ok)
            .find_map(|(name, kind)| (name == "sfld").then_some(kind))
            .expect("sfld column");
        assert_eq!(affinity, "INTEGER");
        let conf: String = connection
            .query_row("SELECT conf FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .expect("conf");
        let parsed: serde_json::Value =
            serde_json::from_str(&conf).expect("JSON");
        assert_eq!(parsed, ranki_storage::schema11_default_conf(Some(0)));
    }

    #[test]
    fn import_destinations_start_with_ankis_stock_note_types() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let connection = open_or_create_for_import(&path, Some(1_700_000_000))
            .expect("create");
        let models: String = connection
            .query_row("SELECT models FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .expect("models");
        let parsed: serde_json::Value =
            serde_json::from_str(&models).expect("JSON");
        let mut names = parsed
            .as_object()
            .expect("models object")
            .values()
            .filter_map(|entry| {
                entry.get("name").and_then(serde_json::Value::as_str)
            })
            .collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "Basic",
                "Basic (and reversed card)",
                "Basic (optional reversed card)",
                "Basic (type in the answer)",
                "Cloze",
                "Image Occlusion",
            ]
        );
    }

    #[test]
    fn created_collections_have_standard_indexes_for_duplicate_checks() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let connection =
            open_or_create(&path, Some(1_700_000_000)).expect("create");
        let indexes = connection
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'index' \
                 ORDER BY name",
            )
            .expect("prepare")
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("indexes");
        assert_eq!(
            indexes.iter().map(String::as_str).collect::<Vec<_>>(),
            [
                "ix_cards_nid",
                "ix_cards_sched",
                "ix_cards_usn",
                "ix_notes_csum",
                "ix_notes_guid",
                "ix_notes_usn",
                "ix_revlog_cid",
                "ix_revlog_usn",
            ]
        );
        let plan = connection
            .prepare(
                "EXPLAIN QUERY PLAN SELECT id, flds FROM notes \
                 WHERE (csum = ?1 OR csum = ?2) AND mid = ?3",
            )
            .expect("prepare")
            .query_map(rusqlite::params![1_i64, 2_i64, 1_i64], |row| {
                row.get::<_, String>(3)
            })
            .expect("query")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("plan");
        assert!(
            plan.iter().any(|line| line.contains("ix_notes_csum")),
            "duplicate check plan: {plan:?}"
        );
    }

    #[test]
    fn import_schema_defers_standard_indexes_until_after_bulk_writes() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let connection = open_or_create_for_import(&path, Some(1_700_000_000))
            .expect("create");
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type = 'index' AND name = 'ix_notes_csum'",
                [],
                |row| row.get(0),
            )
            .expect("index count");
        assert_eq!(count, 0);

        ensure_standard_indexes(&connection).expect("indexes");
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type = 'index' AND name = 'ix_notes_csum'",
                [],
                |row| row.get(0),
            )
            .expect("index count");
        assert_eq!(count, 1);
    }

    #[test]
    fn opened_collections_use_anki_collations() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        {
            let connection = rusqlite::Connection::open(&path).expect("create");
            ranki_storage::register_collations(&connection)
                .expect("seed collations");
            connection
                .execute_batch(
                    "CREATE TABLE notetypes (id INTEGER PRIMARY KEY, \
                     name TEXT NOT NULL COLLATE unicase, config BLOB);
                     CREATE UNIQUE INDEX idx_notetypes_name ON notetypes (name);
                     INSERT INTO notetypes VALUES (1, 'BasiC', x'');",
                )
                .expect("schema");
        }

        let connection = open_collection(&path).expect("open");
        for probe in ["BasiC", "basic"] {
            let found: i64 = connection
                .query_row(
                    "SELECT id FROM notetypes WHERE name = ?1",
                    [probe],
                    |row| row.get(0),
                )
                .expect("a schema 18 index needs the collation");
            assert_eq!(found, 1, "the seek missed {probe}");
        }
    }
}
