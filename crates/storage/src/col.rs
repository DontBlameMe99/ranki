use crate::anki;
use crate::conn::backend;
use crate::conn::column_exists;
use crate::conn::invalid;
use crate::ids::placeholders;
use crate::records;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;
use std::collections::HashSet;
use std::iter::once;
use std::str;

pub fn col_mod(conn: &Connection) -> Result<i64, StoreError> {
    let mut statement = conn
        .prepare_cached("SELECT mod FROM col WHERE id = 1")
        .map_err(backend)?;
    statement.query_row([], |row| row.get(0)).map_err(backend)
}

pub fn conf_text(conn: &Connection) -> Result<String, StoreError> {
    let value: SqlValue = conn
        .query_row("SELECT conf FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(backend)?;
    Ok(match value {
        SqlValue::Text(text) => text,
        SqlValue::Blob(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        SqlValue::Null | SqlValue::Integer(_) | SqlValue::Real(_) => {
            String::new()
        }
    })
}

pub fn legacy_scheduler_v1(conn: &Connection) -> Result<bool, StoreError> {
    // SQLite json_extract returns the first duplicate key, serde_json the last, so a duplicated schedVer takes the parse path. One query carries both probes; any failure takes the parse path.
    let Ok(mut statement) = conn.prepare_cached(
        "SELECT (SELECT COUNT(*) > 1 FROM json_each((SELECT conf FROM col WHERE id = 1)) \
         WHERE key = 'schedVer'), json_type(conf) = 'object', \
         json_extract(conf, '$.schedVer') FROM col WHERE id = 1",
    ) else {
        return legacy_v1_from_conf_text(conn);
    };
    let version: Result<(bool, bool, SqlValue), StoreError> = statement
        .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(backend);
    match version {
        Ok((true, _, _)) | Err(_) => legacy_v1_from_conf_text(conn),
        Ok((false, true, SqlValue::Integer(sched))) => Ok(sched < 2),
        Ok((false, true, _)) => Ok(true),
        Ok((false, false, _)) => Ok(false),
    }
}

fn legacy_v1_from_conf_text(conn: &Connection) -> Result<bool, StoreError> {
    let raw = conf_text(conn)?;
    let object: Json = serde_json::from_str(&raw).unwrap_or(Json::Null);
    Ok(object.is_object()
        && object
            .get("schedVer")
            .and_then(Json::as_i64)
            .is_none_or(|version| version < 2))
}

pub fn conf_has_duplicate_key(conn: &Connection, key: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) > 1 FROM json_each((SELECT conf FROM col WHERE id = 1)) \
         WHERE key = ?1",
        [key],
        |row| row.get::<_, bool>(0),
    )
    .unwrap_or(true)
}

pub fn ensure_due_indexes(conn: &Connection) -> Result<(), StoreError> {
    // The index count answers first: three indexes prove the cards
    // table exists, so the common path skips its probe entirely.
    let existing: i64 = conn
        .prepare_cached(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' \
             AND name IN ('idx_ranki_cards_queue_due', 'idx_ranki_cards_queue_ord', \
                          'idx_ranki_cards_new_gather')",
        )
        .map_err(backend)?
        .query_row([], |row| row.get(0))
        .map_err(backend)?;
    if existing == 3 {
        return Ok(());
    }
    if !records::table_exists(conn, "cards")? {
        return Ok(());
    }
    let mut statement = conn
        .prepare("SELECT name FROM pragma_table_info('cards')")
        .map_err(backend)?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(backend)?
        .collect::<Result<HashSet<_>, _>>()
        .map_err(backend)?;
    if !["queue", "due", "id", "ord", "did", "odid", "odue"]
        .into_iter()
        .all(|name| columns.contains(name))
    {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_ranki_cards_queue_due ON cards (queue, due, id); \
         CREATE INDEX IF NOT EXISTS idx_ranki_cards_queue_ord ON cards (queue, ord, due); \
         CREATE INDEX IF NOT EXISTS idx_ranki_cards_new_gather ON cards (queue, did, due, ord)",
    )
    .map_err(backend)
}

pub fn upgrade_scheduler_v2(conn: &mut Connection) -> Result<bool, StoreError> {
    if records::table_exists(conn, "config")?
        || !legacy_scheduler_v1(conn)?
        || !records::table_exists(conn, "cards")?
        // Another handle may have migrated first, and the revlog update is not idempotent, so eligibility is rechecked in the transaction.
        || !records::table_exists(conn, "revlog")?
        || !column_exists(conn, "revlog", "ease")?
    {
        return Ok(false);
    }
    let transaction = conn.transaction().map_err(backend)?;
    if records::table_exists(&transaction, "config")?
        || !legacy_scheduler_v1(&transaction)?
        || !records::table_exists(&transaction, "cards")?
        || !records::table_exists(&transaction, "revlog")?
        || !column_exists(&transaction, "revlog", "ease")?
    {
        return Ok(false);
    }
    transaction
        .execute(
            "UPDATE revlog SET ease = ease + 1 WHERE ease IN (2, 3) AND type IN (0, 2)",
            [],
        )
        .map_err(backend)?;
    transaction
        .execute(
            "UPDATE cards SET type = 3 WHERE type = 2 AND queue IN (1, 3)",
            [],
        )
        .map_err(backend)?;
    let conf_json = upgraded_conf(&transaction)?;
    let conf_value = serde_json::to_string(&conf_json).map_err(backend)?;
    let current_scm: i64 = transaction
        .query_row("SELECT scm FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(backend)?;
    transaction
        .execute(
            "UPDATE col SET conf = ?1, scm = ?2 WHERE id = 1",
            params![conf_value, next_stamp(current_scm, anki::now_ms()?)],
        )
        .map_err(backend)?;
    transaction.commit().map_err(backend)?;
    Ok(true)
}

fn upgraded_conf(conn: &Connection) -> Result<Json, StoreError> {
    let mut conf_json: Json =
        serde_json::from_str(&conf_text(conn)?).unwrap_or(Json::Null);
    let Some(object) = conf_json.as_object_mut() else {
        return Ok(conf_json);
    };
    let _ = object.insert(String::from("schedVer"), json!(2));
    let _ = object.insert(String::from("sched2021"), json!(true));
    if object.get("creationOffset").is_none() {
        let created: i64 = conn
            .query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
            .map_err(backend)?;
        let offset = anki::local_minutes_west(created)?;
        let _ = object.insert(String::from("creationOffset"), json!(offset));
    }
    if object.get("rollover").is_none() {
        let _ = object.insert(String::from("rollover"), json!(4));
    }
    Ok(conf_json)
}

pub struct ColStamp {
    pub(crate) usn: i32,
    pub(crate) modified: i64,
    pub(crate) scm: i64,
    pub(crate) now_secs: i64,
}

pub struct Graves {
    pub(crate) cards: Vec<Id>,
    pub(crate) notes: Vec<Id>,
    pub(crate) decks: Vec<Id>,
}

pub fn uses_deck_table(
    conn: &Connection,
    col: &records::ColData,
) -> Result<bool, StoreError> {
    if !records::table_exists(conn, "decks")? {
        return Ok(false);
    }
    Ok(col.ver >= 18)
}

pub fn next_stamp(previous: i64, now: i64) -> i64 {
    now.max(previous.saturating_add(1))
}

pub fn col_stamp(col: &records::ColData) -> Result<ColStamp, StoreError> {
    stamp_from(&Stamps {
        modified: col.modified,
        scm: col.scm,
    })
}

pub fn stamp_from(stamps: &Stamps) -> Result<ColStamp, StoreError> {
    let now = anki::now_ms()?;
    Ok(ColStamp {
        usn: -1,
        modified: next_stamp(stamps.modified, now),
        scm: next_stamp(stamps.scm, now),
        now_secs: anki::now_secs()?,
    })
}

pub fn write_col_metadata(
    conn: &Connection,
    stamp: &ColStamp,
    decks_json: Option<&str>,
) -> Result<(), StoreError> {
    if let Some(decks) = decks_json {
        conn.execute(
            "UPDATE col SET mod = ?1, scm = ?2, decks = ?3 WHERE id = 1",
            params![stamp.modified, stamp.scm, decks],
        )
        .map_err(backend)?;
    } else {
        conn.execute(
            "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
            params![stamp.modified, stamp.scm],
        )
        .map_err(backend)?;
    }
    Ok(())
}

/// Moves mod without the structure stamp; deletions and undos leave structure unchanged.
pub fn write_modification(
    conn: &Connection,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE col SET mod = ?1 WHERE id = 1",
        params![stamp.modified],
    )
    .map_err(backend)?;
    Ok(())
}

pub fn write_graves(
    conn: &Connection,
    stamp: &ColStamp,
    graves: &Graves,
) -> Result<(), StoreError> {
    let mut bury = conn
        .prepare_cached(
            "INSERT INTO graves (oid, type, usn) VALUES (?1, ?2, ?3)",
        )
        .map_err(backend)?;
    for (kind, ids) in [
        (0_i64, graves.cards.as_slice()),
        (1_i64, graves.notes.as_slice()),
        (2_i64, graves.decks.as_slice()),
    ] {
        if ids.is_empty() {
            continue;
        }
        let list = placeholders(1, ids.len());
        conn.execute(
            &format!(
                "DELETE FROM graves WHERE oid IN ({list}) AND type = ?{}",
                ids.len().saturating_add(1)
            ),
            params_from_iter(
                ids.iter()
                    .copied()
                    .map(SqlValue::Integer)
                    .chain(once(SqlValue::Integer(kind))),
            ),
        )
        .map_err(backend)?;
        for id in ids {
            bury.execute(params![id, kind, stamp.usn])
                .map_err(backend)?;
        }
    }
    Ok(())
}

pub fn update_col(
    conn: &Connection,
    bump_scm: bool,
) -> Result<i32, StoreError> {
    let stamps = read_stamps(conn)?;
    let stamp = stamp_from(&stamps)?;
    let scm = if bump_scm { stamp.scm } else { stamps.scm };
    conn.execute(
        "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
        params![stamp.modified, scm],
    )
    .map_err(backend)?;
    Ok(stamp.usn)
}

pub struct Stamps {
    pub(crate) modified: i64,
    pub(crate) scm: i64,
}

pub fn read_stamps(conn: &Connection) -> Result<Stamps, StoreError> {
    let mut statement = conn
        .prepare_cached("SELECT mod, scm FROM col WHERE id = 1")
        .map_err(backend)?;
    statement
        .query_row([], |row| {
            Ok(Stamps {
                modified: row.get(0)?,
                scm: row.get(1)?,
            })
        })
        .map_err(backend)
}

pub fn parse_conf(conf: &str) -> Result<Json, StoreError> {
    if conf.trim().is_empty() {
        return Ok(Json::Object(serde_json::Map::new()));
    }
    serde_json::from_str(conf).map_err(|error| invalid(error.to_string()))
}

pub fn config_value(conn: &Connection, key: &str) -> Option<Json> {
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

pub fn config_i64(conn: &Connection, key: &str, default: i64) -> i64 {
    config_value(conn, key)
        .and_then(|value| value.as_i64())
        .unwrap_or(default)
}

pub fn config_table_value(
    conn: &Connection,
    key: &str,
) -> Result<Option<Json>, StoreError> {
    let stored: Option<SqlValue> = conn
        .query_row("SELECT val FROM config WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .map_err(backend)?;
    Ok(match stored {
        Some(SqlValue::Blob(bytes)) => serde_json::from_slice(&bytes).ok(),
        Some(SqlValue::Text(text)) => serde_json::from_str(&text).ok(),
        Some(SqlValue::Integer(number)) => Some(Json::from(number)),
        _ => None,
    })
}

pub struct ConfigEntry<'a> {
    key: &'a str,
    value: &'a Json,
    synced: bool,
}

impl<'a> ConfigEntry<'a> {
    #[must_use]
    pub const fn synced(key: &'a str, value: &'a Json) -> Self {
        Self {
            key,
            value,
            synced: true,
        }
    }

    #[must_use]
    pub const fn local(key: &'a str, value: &'a Json) -> Self {
        Self {
            key,
            value,
            synced: false,
        }
    }

    pub fn write(self, conn: &Connection) -> Result<(), StoreError> {
        if records::table_exists(conn, "config")? {
            self.write_table(conn)
        } else {
            self.write_legacy(conn)
        }
    }

    fn write_table(&self, conn: &Connection) -> Result<(), StoreError> {
        let sql = if self.synced {
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs, usn = excluded.usn"
        } else {
            "INSERT INTO config (key, usn, mtime_secs, val) VALUES (?1, -1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
             mtime_secs = excluded.mtime_secs"
        };
        conn.execute(
            sql,
            params![
                self.key,
                anki::now_secs()?,
                self.value.to_string().into_bytes()
            ],
        )
        .map(|_| ())
        .map_err(backend)
    }

    fn write_legacy(&self, conn: &Connection) -> Result<(), StoreError> {
        let col = records::read_col(conn)?;
        let mut config = parse_conf(&col.conf)?;
        if self.synced {
            let object = config
                .as_object_mut()
                .ok_or_else(|| invalid("conf is not an object"))?;
            let _ = object.insert(self.key.to_owned(), self.value.clone());
        } else if let Some(object) = config.as_object_mut() {
            let _ = object.insert(self.key.to_owned(), self.value.clone());
        }
        let text = serde_json::to_string(&config).map_err(backend)?;
        conn.execute("UPDATE col SET conf = ?1 WHERE id = 1", [text])
            .map(|_| ())
            .map_err(backend)
    }
}
