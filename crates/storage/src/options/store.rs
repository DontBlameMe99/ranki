//! Reading and writing deck options in the collection's active layout.

use super::codec::parse_json;
use super::deck::deck_from_json;
use super::deck::deck_from_proto;
use super::deck::deck_to_json;
use super::deck::deck_to_proto;
use super::preset::preset_from_json;
use super::preset::preset_from_proto;
use super::preset::preset_to_json;
use super::preset::preset_to_proto;
use crate::conn::invalid;
use crate::records;
use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::json;

/// Schema 18 moved decks, presets, and note types into normalized tables.
pub fn normalized(conn: &Connection) -> Result<bool, StoreError> {
    let version = records::read_col_ver(conn)?;
    Ok(version >= 18
        && records::table_exists(conn, "decks")?
        && records::table_exists(conn, "deck_config")?)
}

/// Reads all presets from the collection's active storage layout.
pub fn presets(conn: &Connection) -> Result<Vec<DeckPreset>, StoreError> {
    if !normalized(conn)? {
        let json = conn
            .query_row("SELECT dconf FROM col WHERE id = 1", [], |row| {
                row.get::<_, SqlValue>(0)
            })
            .map_err(crate::backend)?;
        let text = match json {
            SqlValue::Text(text) => text,
            SqlValue::Blob(bytes) => {
                String::from_utf8_lossy(&bytes).into_owned()
            }
            _ => String::new(),
        };
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let value = parse_json(&text, "dconf")?;
        let Some(object) = value.as_object() else {
            return Err(invalid("dconf is not an object"));
        };
        let mut presets = Vec::with_capacity(object.len());
        for (key, entry) in object {
            let id = records::canonical_id(key, "deck config id")?;
            presets.push(preset_from_json(id, entry));
        }
        presets.sort_unstable_by_key(|preset| preset.id);
        return Ok(presets);
    }
    let mut statement = conn
        .prepare("SELECT id, name, mtime_secs, usn, config FROM deck_config")
        .map_err(crate::backend)?;
    let rows = statement
        .query_map([], |row| {
            let config: SqlValue = row.get(4)?;
            Ok((
                row.get::<_, Id>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                i32::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
                config,
            ))
        })
        .map_err(crate::backend)?;
    let mut presets = Vec::new();
    for row in rows {
        let (id, name, mtime, usn, value) = row.map_err(crate::backend)?;
        let bytes = match value {
            SqlValue::Blob(bytes) => bytes,
            _ => Vec::new(),
        };
        presets.push(preset_from_proto(id, name, mtime, usn, &bytes));
    }
    presets.sort_unstable_by_key(|preset| preset.id);
    Ok(presets)
}

/// Reads all effective decks from the collection's active storage layout.
pub fn effective_decks(
    conn: &Connection,
) -> Result<Vec<EffectiveDeck>, StoreError> {
    if normalized(conn)? {
        return decks_from_tables(conn);
    }
    let json = records::read_col_decks(conn)?;
    let value = parse_json(&json, "decks")?;
    let Some(object) = value.as_object() else {
        return Err(invalid("decks is not an object"));
    };
    let mut decks = Vec::with_capacity(object.len());
    for (key, entry) in object {
        let id = records::canonical_id(key, "deck id")?;
        decks.push(deck_from_json(id, entry));
    }
    decks.sort_unstable_by_key(|deck| deck.id);
    Ok(decks)
}

fn decks_from_tables(
    conn: &Connection,
) -> Result<Vec<EffectiveDeck>, StoreError> {
    let mut statement = conn
        .prepare("SELECT id, name, common, kind FROM decks")
        .map_err(crate::backend)?;
    let rows = statement
        .query_map([], |row| {
            let common: SqlValue = row.get(2)?;
            let kind: SqlValue = row.get(3)?;
            Ok((row.get::<_, Id>(0)?, row.get::<_, String>(1)?, common, kind))
        })
        .map_err(crate::backend)?;
    let mut decks = Vec::new();
    for row in rows {
        let (id, name, common, kind) = row.map_err(crate::backend)?;
        let blob = |value: SqlValue| match value {
            SqlValue::Blob(bytes) => bytes,
            _ => Vec::new(),
        };
        decks.push(deck_from_proto(id, &name, &blob(common), &blob(kind)));
    }
    decks.sort_unstable_by_key(|deck| deck.id);
    Ok(decks)
}

fn atomic_write(
    conn: &Connection,
    write: impl FnOnce(&Connection) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    if conn.is_autocommit() {
        let transaction =
            conn.unchecked_transaction().map_err(crate::backend)?;
        write(&transaction)?;
        transaction.commit().map_err(crate::backend)
    } else {
        write(conn)
    }
}

/// Writes one preset back to whatever layout the collection uses.
pub fn write_preset(
    conn: &Connection,
    preset: &DeckPreset,
) -> Result<(), StoreError> {
    if normalized(conn)? {
        atomic_write(conn, |conn| {
            let col = records::read_col(conn)?;
            let stamp = crate::col_stamp(&col)?;
            conn.execute(
                "INSERT INTO deck_config (id, name, mtime_secs, usn, config) VALUES (?5, ?1, ?2, ?3, ?4) \
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, \
                 mtime_secs = excluded.mtime_secs, usn = excluded.usn, config = excluded.config",
                params![
                    preset.name,
                    stamp.now_secs,
                    stamp.usn,
                    preset_to_proto(preset),
                    preset.id,
                ],
            )
            .map_err(crate::backend)?;
            conn.execute(
                "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
                params![stamp.modified, stamp.scm],
            )
            .map_err(crate::backend)?;
            Ok(())
        })?;
    } else {
        atomic_write(conn, |conn| {
            let col = records::read_col(conn)?;
            let stamp = crate::col_stamp(&col)?;
            let mut decks = parse_json(&col.dconf, "dconf")?;
            let Some(object) = decks.as_object_mut() else {
                return Err(invalid("dconf is not an object"));
            };
            let mut stamped = preset.clone();
            stamped.mtime_secs = stamp.now_secs;
            stamped.usn = stamp.usn;
            object.insert(preset.id.to_string(), preset_to_json(&stamped));
            let json = serde_json::to_string(&decks)
                .map_err(|error| invalid(error.to_string()))?;
            conn.execute(
                "UPDATE col SET mod = ?1, scm = ?2, dconf = ?3 WHERE id = 1",
                params![stamp.modified, stamp.scm, json],
            )
            .map_err(crate::backend)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Writes one deck back to whatever layout the collection uses.
pub fn write_deck(
    conn: &Connection,
    deck: &EffectiveDeck,
) -> Result<(), StoreError> {
    write_deck_with_layout(conn, deck, normalized(conn)?)
}

/// Writes one deck back, taking the layout flag from the caller so a
/// burst of writes in one transaction probes the schema once.
pub fn write_deck_with_layout(
    conn: &Connection,
    deck: &EffectiveDeck,
    normalized: bool,
) -> Result<(), StoreError> {
    if normalized {
        let (common, kind) = deck_to_proto(deck);
        atomic_write(conn, |conn| {
            let stamp =
                crate::col::stamp_from(&crate::col::read_stamps(conn)?)?;
            let updated = conn
                .execute(
                    "UPDATE decks SET name = ?1, mtime_secs = ?2, usn = ?3, common = ?4, kind = ?5 WHERE id = ?6",
                    params![
                        crate::anki::encode_deck_name(&deck.name),
                        stamp.now_secs,
                        stamp.usn,
                        common,
                        kind,
                        deck.id,
                    ],
                )
                .map_err(crate::backend)?;
            if updated != 1 {
                return Err(invalid("unknown deck id"));
            }
            conn.execute(
                "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
                params![stamp.modified, stamp.scm],
            )
            .map_err(crate::backend)?;
            Ok(())
        })?;
        return Ok(());
    }
    atomic_write(conn, |conn| {
        let stamp = crate::col::stamp_from(&crate::col::read_stamps(conn)?)?;
        let decks_text = records::read_col_decks(conn)?;
        let mut decks = parse_json(&decks_text, "decks")?;
        let Some(object) = decks.as_object_mut() else {
            return Err(invalid("decks is not an object"));
        };
        let mut entry = deck_to_json(deck);
        if let Some(entry_object) = entry.as_object_mut() {
            entry_object.insert("mod".into(), json!(stamp.now_secs));
            entry_object.insert("usn".into(), json!(stamp.usn));
        }
        if !object.contains_key(&deck.id.to_string()) {
            return Err(invalid("unknown deck id"));
        }
        object.insert(deck.id.to_string(), entry);
        let json = serde_json::to_string(&decks)
            .map_err(|error| invalid(error.to_string()))?;
        conn.execute(
            "UPDATE col SET mod = ?1, scm = ?2, decks = ?3 WHERE id = 1",
            params![stamp.modified, stamp.scm, json],
        )
        .map_err(crate::backend)?;
        Ok(())
    })?;
    Ok(())
}
