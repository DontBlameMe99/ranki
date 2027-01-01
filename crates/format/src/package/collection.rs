use std::path::Path;

use rusqlite::Connection;
use rusqlite::MAIN_DB;
use rusqlite::OptionalExtension;
use rusqlite::backup::Backup;
use rusqlite::backup::Progress;
use rusqlite::backup::StepResult;
use rusqlite::params;
use serde_json::Value;
use tempfile::Builder;
use tempfile::NamedTempFile;

use crate::FormatError;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;
use crate::error::io_error;
use crate::error::json_error;
use crate::schema;

use super::sql::table_exists;

const DAY_MILLIS: i64 = 86_400_000;

const FUTURE_ID_SLACK_MILLIS: i64 = DAY_MILLIS * 30;

pub fn collection_schema_version(
    collection: &Path,
) -> Result<i64, FormatError> {
    let connection = schema::open_collection_read_only(collection)?;
    schema_version_of(&connection)
}

pub fn schema_version_of(connection: &Connection) -> Result<i64, FormatError> {
    let version: Option<i64> = connection
        .query_row("SELECT ver FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read collection schema version"))?;
    version.ok_or_else(|| FormatError::new("collection has no metadata row"))
}

pub fn validate_collection_ids(
    connection: &Connection,
) -> Result<(), FormatError> {
    let id: Option<i64> = connection
        .query_row("SELECT id FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read collection identifier"))?;
    if id.is_none() {
        return Err(FormatError::new("collection has no identifier"));
    }
    let now = schema::current_time()?
        .checked_mul(1000)
        .and_then(|millis| millis.checked_add(1_000))
        .and_then(|millis| millis.checked_add(FUTURE_ID_SLACK_MILLIS))
        .ok_or_else(|| FormatError::new("system clock out of range"))?;
    for table in ["notes", "cards", "revlog"] {
        if !table_exists(connection, table)? {
            continue;
        }
        let invalid_id: Option<i64> = connection
            .query_row(
                &format!(
                    "SELECT id FROM {table} WHERE id <= 0 OR id > ?1 LIMIT 1"
                ),
                params![now],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error(format!(
                "cannot validate {table} identifiers"
            )))?;
        if let Some(invalid) = invalid_id {
            return Err(FormatError::new(format!(
                "invalid {table} identifier: {invalid}"
            )));
        }
    }
    Ok(())
}

pub fn backup_collection(
    collection: &Path,
    backup: &Path,
) -> Result<(), FormatError> {
    let source = schema::open_collection(collection)?;
    source
        .backup(MAIN_DB, backup, None::<fn(Progress)>)
        .map_err(db_error("cannot back up collection"))
}

pub fn snapshot_collection(
    collection: &Path,
) -> Result<NamedTempFile, FormatError> {
    if !collection.is_file() {
        return Err(FormatError::new(format!(
            "collection does not exist: {}",
            collection.display()
        )));
    }
    let source = schema::open_collection(collection)?;
    let parent = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let snapshot = Builder::new()
        .prefix(".ranki-export-")
        .suffix(".anki2")
        .tempfile_in(parent)
        .map_err(io_error("cannot create collection snapshot"))?;
    let mut snapshot_db = schema::open_snapshot_collection(snapshot.path())?;
    {
        let backup = Backup::new(&source, &mut snapshot_db)
            .map_err(db_error("cannot snapshot collection"))?;
        let result = backup
            .step(-1)
            .map_err(db_error("cannot snapshot collection"))?;
        if result != StepResult::Done {
            return Err(FormatError::new("collection snapshot is busy"));
        }
    }
    // Backup copies the source's WAL header, so reset the snapshot to a rollback-journal database.
    schema::configure_snapshot_connection(&snapshot_db)?;
    drop(source);
    {
        let transaction = snapshot_db
            .transaction()
            .map_err(db_error("cannot normalize collection snapshot"))?;
        normalize_pending_usns(&transaction)?;
        normalize_col_metadata(&transaction)?;
        transaction
            .commit()
            .map_err(db_error("cannot commit collection snapshot"))?;
    }
    drop(snapshot_db);
    Ok(snapshot)
}

pub(super) fn normalize_pending_usns(
    conn: &Connection,
) -> Result<(), FormatError> {
    let rows = conn.query_all(
        Query::new(
            "SELECT name FROM sqlite_master WHERE type = 'table'",
            "cannot inspect collection snapshot",
        ),
        |row| row.get::<_, String>(0),
    )?;
    for table in rows {
        if [
            "notes",
            "cards",
            "revlog",
            "graves",
            "config",
            "notetypes",
            "templates",
            "decks",
            "deck_config",
            "tags",
            "col",
        ]
        .contains(&table.as_str())
        {
            normalize_table_usns(conn, &table)?;
        }
    }
    Ok(())
}

fn normalize_table_usns(
    conn: &Connection,
    table: &str,
) -> Result<(), FormatError> {
    let pending: i64 = conn
        .query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE usn < 0)"),
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot normalize pending sync ids"))?;
    if pending == 0 {
        return Ok(());
    }
    let index = match table {
        "notes" => Some("ix_notes_usn"),
        "cards" => Some("ix_cards_usn"),
        "revlog" => Some("ix_revlog_usn"),
        _ => None,
    };
    let existed = match index {
        Some(name) => drop_usn_index(conn, table, name)?,
        None => None,
    };
    conn.execute(&format!("UPDATE {table} SET usn = 0 WHERE usn < 0"), [])
        .map_err(db_error("cannot normalize pending sync ids"))?;
    if let Some(name) = existed {
        conn.execute(&format!("CREATE INDEX {name} ON {table} (usn)"), [])
            .map_err(db_error("cannot recreate pending sync index"))?;
    }
    Ok(())
}

fn drop_usn_index(
    conn: &Connection,
    table: &str,
    name: &'static str,
) -> Result<Option<&'static str>, FormatError> {
    let synced: i64 = conn
        .query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE usn >= 0)"),
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect pending sync rows"))?;
    if synced != 0 {
        return Ok(None);
    }
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect pending sync indexes"))?;
    if count == 0 {
        return Ok(None);
    }
    conn.execute(&format!("DROP INDEX {name}"), [])
        .map_err(db_error("cannot drop pending sync index"))?;
    Ok(Some(name))
}

pub(super) fn normalize_col_metadata(
    conn: &Connection,
) -> Result<(), FormatError> {
    let keys = ["conf", "models", "decks", "dconf", "tags"];
    let row = conn
        .query_row(
            "SELECT conf, models, decks, dconf, tags FROM col WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()
        .map_err(db_error("cannot read collection metadata"))?;
    let Some(values) = row else {
        return Ok(());
    };
    for (key, value) in keys
        .into_iter()
        .zip([values.0, values.1, values.2, values.3, values.4])
    {
        let Some(text) = value else { continue };
        if !text.contains("\"usn\":-1") {
            continue;
        }
        let serialized = normalize_metadata(&text)?;
        if serialized != text {
            conn.execute(
                &format!("UPDATE col SET {key} = ?1 WHERE id = 1"),
                [serialized],
            )
            .map_err(db_error("cannot normalize pending sync ids"))?;
        }
    }
    Ok(())
}

fn normalize_metadata(raw: &str) -> Result<String, FormatError> {
    let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
        return Ok(raw.to_owned());
    };
    serde_json::to_string(&normalize_usn(parsed))
        .map_err(json_error("cannot encode collection metadata"))
}

fn normalize_usn(value: Value) -> Value {
    match value {
        Value::Object(mut map) => {
            if map
                .get("usn")
                .is_some_and(|entry| entry.as_i64() == Some(-1))
            {
                let _ = map.insert("usn".to_owned(), Value::from(0));
            }
            Value::Object(
                map.into_iter()
                    .map(|(key, entry)| (key, normalize_usn(entry)))
                    .collect(),
            )
        }
        Value::Array(items) => {
            Value::Array(items.into_iter().map(normalize_usn).collect())
        }
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)) => other,
    }
}
