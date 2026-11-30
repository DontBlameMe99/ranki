//! Deck steps, retention and position helpers for scheduling cards.

use crate::anki;
use crate::col::parse_conf;
use crate::col::parse_position;
use crate::conn::backend;
use crate::conn::invalid;
use crate::records;
use ranki_model::DeckSteps;
use ranki_model::Id;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value as Json;
use serde_json::json;

pub fn clamped_retention(value: f32) -> f32 {
    if (0.7..=0.99).contains(&value) {
        value
    } else {
        0.9
    }
}

pub fn read_deck_steps(
    conn: &Connection,
    deck_id: Id,
) -> Result<DeckSteps, StoreError> {
    if let Some(steps) = modern_deck_steps(conn, deck_id)? {
        return Ok(steps);
    }
    if let Some(steps) = legacy_deck_steps(conn, deck_id)? {
        return Ok(steps);
    }
    Ok(DeckSteps::default())
}

#[expect(
    clippy::excessive_nesting,
    clippy::shadow_reuse,
    reason = "deck lookup keeps Anki's metadata fallbacks together"
)]
pub fn legacy_deck_steps(
    conn: &Connection,
    deck_id: Id,
) -> Result<Option<DeckSteps>, StoreError> {
    let raw: Option<(String, String)> = conn
        .query_row("SELECT decks, dconf FROM col WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()
        .map_err(backend)?;
    let Some((decks, dconf)) = raw else {
        return Ok(None);
    };
    let decks: Json = serde_json::from_str(&decks)
        .map_err(|error| invalid(error.to_string()))?;
    let dconf: Json = serde_json::from_str(&dconf)
        .map_err(|error| invalid(error.to_string()))?;
    let Some(deck) = decks.get(deck_id.to_string()).or_else(|| {
        decks.as_object().and_then(|entries| {
            entries.values().find(|entry| {
                entry.get("id").and_then(Json::as_i64) == Some(deck_id)
            })
        })
    }) else {
        return Ok(None);
    };
    let config_id = deck
        .get("conf")
        .and_then(Json::as_i64)
        .filter(|id| *id > 0)
        .unwrap_or(1);
    let Some(config) = dconf.get(config_id.to_string()) else {
        return Ok(None);
    };
    let learning = config
        .get("new")
        .and_then(|new| new.get("delays"))
        .and_then(Json::as_array);
    let relearning = config
        .get("lapse")
        .and_then(|lapse| lapse.get("delays"))
        .and_then(Json::as_array);
    if learning.is_none() && relearning.is_none() {
        return Ok(None);
    }
    Ok(Some(DeckSteps {
        learning: steps_from_json_minutes(learning.unwrap_or(&Vec::new())),
        relearning: steps_from_json_minutes(relearning.unwrap_or(&Vec::new())),
    }))
}

#[expect(
    clippy::shadow_reuse,
    reason = "decoded blobs replace their optional query results"
)]
pub fn modern_deck_steps(
    conn: &Connection,
    deck_id: Id,
) -> Result<Option<DeckSteps>, StoreError> {
    if !records::table_exists(conn, "decks")?
        || !records::table_exists(conn, "deck_config")?
    {
        return Ok(None);
    }
    let kind: Option<Vec<u8>> = conn
        .query_row("SELECT kind FROM decks WHERE id = ?1", [deck_id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(backend)?;
    let Some(kind) = kind else {
        return Ok(None);
    };
    let Some(config_id) = anki::deck_kind_config_id(&kind) else {
        return Ok(None);
    };
    let config: Option<Vec<u8>> = conn
        .query_row(
            "SELECT config FROM deck_config WHERE id = ?1",
            [config_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(backend)?;
    let Some(config) = config else {
        return Ok(None);
    };
    Ok(Some(DeckSteps {
        learning: steps_from_float_minutes(&anki::protobuf_floats(&config, 1)),
        relearning: steps_from_float_minutes(&anki::protobuf_floats(
            &config, 2,
        )),
    }))
}

pub fn steps_from_json_minutes(values: &[Json]) -> Vec<u32> {
    values
        .iter()
        .filter_map(Json::as_f64)
        .filter_map(minutes_to_seconds)
        .collect()
}

pub fn steps_from_float_minutes(values: &[f32]) -> Vec<u32> {
    values
        .iter()
        .copied()
        .map(f64::from)
        .filter_map(minutes_to_seconds)
        .collect()
}

pub fn minutes_to_seconds(minutes: f64) -> Option<u32> {
    let seconds = (minutes * 60.0).round();
    if !(1.0..=f64::from(u32::MAX)).contains(&seconds) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "seconds are checked against the u32 range"
    )]
    let value = seconds as u32;
    Some(value)
}

/// Reads the next new-card position.
///
/// Schema-18 collections keep configuration in the `config` table and leave
/// `col.conf` empty, so both paths are supported.
pub fn next_position(conn: &Connection) -> Result<i64, StoreError> {
    if records::table_exists(conn, "config")? {
        let stored: Option<SqlValue> = conn
            .query_row(
                "SELECT val FROM config WHERE key = 'nextPos'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let position = match stored {
            Some(SqlValue::Blob(bytes)) => parse_position(&bytes),
            Some(SqlValue::Text(text)) => text.parse().ok(),
            Some(SqlValue::Integer(value)) => Some(value),
            _ => None,
        };
        return Ok(position.unwrap_or(1));
    }
    let col = records::read_col(conn)?;
    let config = parse_conf(&col.conf)?;
    Ok(config.get("nextPos").and_then(Json::as_i64).unwrap_or(1))
}

pub fn set_next_position(
    transaction: &Transaction<'_>,
    position: i64,
) -> Result<(), StoreError> {
    if records::table_exists(transaction, "config")? {
        return transaction
            .execute(
                "INSERT INTO config (key, usn, mtime_secs, val) \
                 VALUES ('nextPos', -1, ?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET val = excluded.val, \
                 mtime_secs = excluded.mtime_secs, usn = excluded.usn",
                params![anki::now_secs()?, position.to_string().into_bytes()],
            )
            .map(|_| ())
            .map_err(backend);
    }
    let col = records::read_col(transaction)?;
    let mut config = parse_conf(&col.conf)?;
    let object = config
        .as_object_mut()
        .ok_or_else(|| invalid("conf is not an object"))?;
    object.insert("nextPos".into(), json!(position));
    let config_json = serde_json::to_string(&config)
        .map_err(|error| invalid(error.to_string()))?;
    transaction
        .execute("UPDATE col SET conf = ?1 WHERE id = 1", [config_json])
        .map(|_| ())
        .map_err(backend)
}
