//! Reading and writing the scheduler settings kept in `col.conf`.

use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;

use crate::anki;
use crate::backend;
use crate::options;
use crate::records;

const DEFAULT_LEARN_AHEAD_SECS: i64 = 1200;

fn read_config_value(conn: &Connection, key: &str) -> Option<Json> {
    let stored: Option<Vec<u8>> = conn
        .query_row("SELECT val FROM config WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .unwrap_or(None);
    if let Some(bytes) = stored
        && let Ok(value) = serde_json::from_slice::<Json>(&bytes)
    {
        return Some(value);
    }
    let path = format!("$.{key}");
    let value: Option<SqlValue> = conn
        .query_row(
            "SELECT json_extract(conf, ?1) FROM col WHERE id = 1",
            [path],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None);
    match value {
        Some(SqlValue::Integer(number)) => Some(json!(number)),
        Some(SqlValue::Real(number)) => Some(json!(number)),
        Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
        _ => None,
    }
}

pub fn config_number(conn: &Connection, key: &str, default: i64) -> i64 {
    read_config_value(conn, key)
        .and_then(|value| value.as_i64())
        .unwrap_or(default)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the Store contract returns a Result for collection reads"
)]
pub fn learn_ahead_secs(conn: &Connection) -> Result<i64, StoreError> {
    let secs = config_number(conn, "collapseTime", DEFAULT_LEARN_AHEAD_SECS);
    Ok(secs.clamp(0, 86_400))
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "these flags mirror independent collection booleans"
)]
#[derive(Clone, Copy)]
pub(super) struct QueueConfig {
    pub(super) learn_ahead: i64,
    pub(super) new_ignores_review: bool,
    pub(super) all_parents: bool,
    pub(super) last_unburied: i64,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            learn_ahead: DEFAULT_LEARN_AHEAD_SECS,
            new_ignores_review: false,
            all_parents: false,
            last_unburied: 0,
        }
    }
}

fn sql_number(value: SqlValue) -> Option<i64> {
    match value {
        SqlValue::Integer(number) => Some(number),
        SqlValue::Text(text) => text.parse().ok(),
        SqlValue::Real(_) | SqlValue::Null | SqlValue::Blob(_) => None,
    }
}

pub(super) fn queue_config(conn: &Connection) -> QueueConfig {
    let mut config = QueueConfig::default();
    if let Ok(row) = conn.query_row(
        "SELECT json_extract(conf, '$.collapseTime'), \
         json_extract(conf, '$.newCardsIgnoreReviewLimit'), \
         json_extract(conf, '$.applyAllParentLimits'), \
         json_extract(conf, '$.lastUnburied') FROM col WHERE id = 1",
        [],
        |row| {
            Ok((
                row.get::<_, SqlValue>(0)?,
                row.get::<_, SqlValue>(1)?,
                row.get::<_, SqlValue>(2)?,
                row.get::<_, SqlValue>(3)?,
            ))
        },
    ) {
        if let Some(value) = sql_number(row.0) {
            config.learn_ahead = value;
        }
        config.new_ignores_review = sql_number(row.1) == Some(1);
        config.all_parents = sql_number(row.2) == Some(1);
        if let Some(value) = sql_number(row.3) {
            config.last_unburied = value;
        }
    }
    if let Ok(mut statement) = conn.prepare(
        "SELECT key, val FROM config WHERE key IN ('collapseTime', \
         'newCardsIgnoreReviewLimit', 'applyAllParentLimits', 'lastUnburied')",
    ) && let Ok(rows) = statement.query_map([], |row| {
        let key: String = row.get(0)?;
        let value: Vec<u8> = row.get(1)?;
        Ok((key, value))
    }) {
        for row in rows.flatten() {
            let parsed: Option<Json> = serde_json::from_slice(&row.1).ok();
            match (row.0.as_str(), parsed) {
                ("collapseTime", Some(value)) => {
                    if let Some(number) = value.as_i64() {
                        config.learn_ahead = number;
                    }
                }
                ("newCardsIgnoreReviewLimit", Some(value)) => {
                    config.new_ignores_review =
                        value.as_bool().unwrap_or(false);
                }
                ("applyAllParentLimits", Some(value)) => {
                    config.all_parents = value.as_bool().unwrap_or(false);
                }
                ("lastUnburied", Some(value)) => {
                    if let Some(number) = value.as_i64() {
                        config.last_unburied = number;
                    }
                }
                _ => {}
            }
        }
    }
    config.learn_ahead = config.learn_ahead.clamp(0, 86_400);
    config
}

pub(super) fn set_config_number(
    conn: &Connection,
    key: &str,
    value: i64,
) -> Result<(), StoreError> {
    let encoded = value.to_string();
    if records::table_exists(conn, "config")? {
        conn.execute(
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs",
            params![key, anki::now_secs()?, encoded.as_bytes()],
        )
        .map_err(backend)?;
        return Ok(());
    }
    let col = records::read_col(conn)?;
    let mut config = crate::parse_conf(&col.conf)?;
    if let Some(object) = config.as_object_mut() {
        let _ = object.insert(key.to_owned(), json!(value));
    }
    let text = serde_json::to_string(&config).map_err(backend)?;
    conn.execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
        .map_err(backend)?;
    Ok(())
}

/// Reads Anki's collection-wide `newCardsIgnoreReviewLimit` flag.
pub fn new_cards_ignore_review_limit(conn: &Connection) -> bool {
    queue_config(conn).new_ignores_review
}

/// Writes Anki's collection-wide `newCardsIgnoreReviewLimit` flag.
///
/// Anki stores this flag in the collection config rather than on a deck
/// preset, so the deck options editor can show it but cannot scope it to one
/// deck.
pub fn write_new_cards_ignore_review_limit(
    conn: &Connection,
    value: bool,
) -> Result<(), StoreError> {
    const KEY: &str = "newCardsIgnoreReviewLimit";
    let encoded = serde_json::to_vec(&json!(value)).map_err(backend)?;
    if options::normalized(conn)? && records::table_exists(conn, "config")? {
        conn.execute(
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs",
            params![KEY, anki::now_secs()?, encoded],
        )
        .map_err(backend)?;
    } else {
        let col = records::read_col(conn)?;
        let mut config = crate::parse_conf(&col.conf)?;
        if let Some(object) = config.as_object_mut() {
            let _ = object.insert(KEY.to_owned(), json!(value));
        }
        let text = serde_json::to_string(&config).map_err(backend)?;
        conn.execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
            .map_err(backend)?;
    }
    let stamp = crate::col_stamp(&records::read_col(conn)?)?;
    conn.execute("UPDATE col SET mod = ?1 WHERE id = 1", [stamp.modified])
        .map_err(backend)?;
    Ok(())
}
