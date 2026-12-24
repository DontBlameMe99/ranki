use super::codec::parse_json;
use super::deck::StoredDeck;
use super::deck::deck_from_json;
use super::deck::deck_from_proto;
use super::deck::deck_to_json;
use super::deck::deck_to_proto;
use super::preset::StoredPreset;
use super::preset::preset_from_json;
use super::preset::preset_to_json;
use super::preset::preset_to_proto;
use crate::anki::encode_deck_name;
use crate::backend;
use crate::col::col_stamp;
use crate::col::read_stamps;
use crate::col::stamp_from;
use crate::conn::Query;
use crate::conn::invalid;
use crate::ids::ColStamp;
use crate::records;
use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::json;

#[derive(Clone, Copy)]
pub enum DeckWriteTarget<'a> {
    Normalized(&'a ColStamp),
    Legacy(&'a ColStamp),
}

pub fn normalized(conn: &Connection) -> Result<bool, StoreError> {
    let version = records::read_col_ver(conn)?;
    Ok(version >= 18
        && records::table_exists(conn, "decks")?
        && records::table_exists(conn, "deck_config")?)
}

pub fn presets(conn: &Connection) -> Result<Vec<DeckPreset>, StoreError> {
    let mut presets = if normalized(conn)? {
        presets_from_tables(conn)?
    } else {
        presets_from_json(conn)?
    };
    presets.sort_unstable_by_key(|preset| preset.id);
    Ok(presets)
}

fn presets_from_json(conn: &Connection) -> Result<Vec<DeckPreset>, StoreError> {
    let json: SqlValue = conn
        .query_row("SELECT dconf FROM col WHERE id = 1", [], |row| row.get(0))
        .map_err(backend)?;
    let text = text_value(json);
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
    Ok(presets)
}

fn presets_from_tables(
    conn: &Connection,
) -> Result<Vec<DeckPreset>, StoreError> {
    Query::new(
        "SELECT id, name, mtime_secs, usn, config FROM deck_config",
        [],
    )
    .fetch_all(conn, |row| {
        let blob = blob_value(row.get::<_, SqlValue>(4)?);
        let stored = StoredPreset {
            id: row.get(0)?,
            name: row.get(1)?,
            mtime_secs: row.get(2)?,
            usn: i32::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
            bytes: &blob,
        };
        Ok(stored.decode())
    })
}

fn text_value(value: SqlValue) -> String {
    match value {
        SqlValue::Text(text) => text,
        SqlValue::Blob(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        SqlValue::Null | SqlValue::Integer(_) | SqlValue::Real(_) => {
            String::new()
        }
    }
}

fn blob_value(value: SqlValue) -> Vec<u8> {
    match value {
        SqlValue::Blob(bytes) => bytes,
        SqlValue::Null
        | SqlValue::Integer(_)
        | SqlValue::Real(_)
        | SqlValue::Text(_) => Vec::new(),
    }
}

pub fn effective_decks(
    conn: &Connection,
) -> Result<Vec<EffectiveDeck>, StoreError> {
    let mut decks = if normalized(conn)? {
        decks_from_tables(conn)?
    } else {
        decks_from_json(conn)?
    };
    decks.sort_unstable_by_key(|deck| deck.id);
    Ok(decks)
}

fn decks_from_json(
    conn: &Connection,
) -> Result<Vec<EffectiveDeck>, StoreError> {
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
    Ok(decks)
}

fn decks_from_tables(
    conn: &Connection,
) -> Result<Vec<EffectiveDeck>, StoreError> {
    Query::new("SELECT id, name, common, kind FROM decks", []).fetch_all(
        conn,
        |row| {
            let name: String = row.get(1)?;
            let common = blob_value(row.get::<_, SqlValue>(2)?);
            let kind = blob_value(row.get::<_, SqlValue>(3)?);
            let stored = StoredDeck {
                id: row.get(0)?,
                name: &name,
                common: &common,
                kind: &kind,
            };
            Ok(deck_from_proto(stored))
        },
    )
}

fn atomic_write(
    conn: &Connection,
    write: impl FnOnce(&Connection) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    if conn.is_autocommit() {
        let transaction = conn.unchecked_transaction().map_err(backend)?;
        write(&transaction)?;
        transaction.commit().map_err(backend)
    } else {
        write(conn)
    }
}

pub fn write_preset(
    conn: &Connection,
    preset: &DeckPreset,
) -> Result<(), StoreError> {
    if normalized(conn)? {
        write_preset_tables(conn, preset)
    } else {
        write_preset_legacy(conn, preset)
    }
}

fn write_preset_tables(
    conn: &Connection,
    preset: &DeckPreset,
) -> Result<(), StoreError> {
    atomic_write(conn, |tx| {
        let col = records::read_col(tx)?;
        let stamp = col_stamp(&col)?;
        tx.execute(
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
        .map_err(backend)?;
        tx.execute(
            "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
            params![stamp.modified, stamp.scm],
        )
        .map_err(backend)?;
        Ok(())
    })
}

fn write_preset_legacy(
    conn: &Connection,
    preset: &DeckPreset,
) -> Result<(), StoreError> {
    atomic_write(conn, |tx| {
        let col = records::read_col(tx)?;
        let stamp = col_stamp(&col)?;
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
        tx.execute(
            "UPDATE col SET mod = ?1, scm = ?2, dconf = ?3 WHERE id = 1",
            params![stamp.modified, stamp.scm, json],
        )
        .map_err(backend)?;
        Ok(())
    })
}

pub fn write_deck(
    conn: &Connection,
    deck: &EffectiveDeck,
) -> Result<(), StoreError> {
    write_deck_with_layout(conn, deck, normalized(conn)?)
}

pub fn write_deck_with_layout(
    conn: &Connection,
    deck: &EffectiveDeck,
    normalized: bool,
) -> Result<(), StoreError> {
    // The stamp is read inside the write transaction: reading it
    // first would let two writers compute the same stamp and commit
    // different deck changes under one col.mod cache key.
    atomic_write(conn, |tx| {
        let stamp = stamp_from(&read_stamps(tx)?)?;
        let target = if normalized {
            DeckWriteTarget::Normalized(&stamp)
        } else {
            DeckWriteTarget::Legacy(&stamp)
        };
        write_deck_stamped(tx, deck, target)
    })
}

/// Writes one deck with a caller-computed stamp, so a burst of counter
/// writes in one transaction reads the stamps once and can keep the
/// schema stamp untouched instead of restoring it afterwards.
pub fn write_deck_stamped(
    conn: &Connection,
    deck: &EffectiveDeck,
    target: DeckWriteTarget<'_>,
) -> Result<(), StoreError> {
    match target {
        DeckWriteTarget::Normalized(stamp) => {
            write_deck_tables(conn, deck, stamp)
        }
        DeckWriteTarget::Legacy(stamp) => write_deck_legacy(conn, deck, stamp),
    }
}

fn write_deck_tables(
    conn: &Connection,
    deck: &EffectiveDeck,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    let (common, kind) = deck_to_proto(deck);
    atomic_write(conn, |tx| {
        let updated = tx
            .execute(
                "UPDATE decks SET name = ?1, mtime_secs = ?2, usn = ?3, common = ?4, kind = ?5 WHERE id = ?6",
                params![
                    encode_deck_name(&deck.name),
                    stamp.now_secs,
                    stamp.usn,
                    common,
                    kind,
                    deck.id,
                ],
            )
            .map_err(backend)?;
        if updated != 1 {
            return Err(invalid("unknown deck id"));
        }
        tx.execute(
            "UPDATE col SET mod = ?1, scm = ?2 WHERE id = 1",
            params![stamp.modified, stamp.scm],
        )
        .map_err(backend)?;
        Ok(())
    })
}

fn write_deck_legacy(
    conn: &Connection,
    deck: &EffectiveDeck,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    atomic_write(conn, |tx| {
        let decks_text = records::read_col_decks(tx)?;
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
        tx.execute(
            "UPDATE col SET mod = ?1, scm = ?2, decks = ?3 WHERE id = 1",
            params![stamp.modified, stamp.scm, json],
        )
        .map_err(backend)?;
        Ok(())
    })
}
