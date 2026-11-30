//! Reading decks, presets and note types out of one collection database.

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::types::Value as SqlValue;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;
use ranki_model::NoteModel;

use crate::FormatError;
use crate::error::db_error;
use crate::error::json_error;

use super::ColMeta;
use super::Layout;
use super::Metadata;
use super::SourceBlobs;
use super::has_table;
use super::raw_stamps;

pub(super) fn read_col_meta(
    connection: &Connection,
    prefix: &str,
) -> Result<ColMeta, FormatError> {
    let sql =
        format!("SELECT crt, usn, ver, conf FROM {prefix}.col WHERE id = 1");
    let row = connection
        .query_row(&sql, [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, SqlValue>(3)?,
            ))
        })
        .optional()
        .map_err(db_error(format!(
            "cannot read {prefix} collection metadata"
        )))?
        .ok_or_else(|| {
            FormatError::new(format!("{prefix} collection has no metadata row"))
        })?;
    let conf = match row.3 {
        SqlValue::Text(text) => decode_json(Some(text), "conf")?,
        SqlValue::Blob(bytes) => serde_json::from_slice(&bytes)
            .map_err(json_error("invalid collection conf JSON"))?,
        _ => Value::Object(Map::new()),
    };
    let load_balancer = conf
        .get("loadBalancerEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let layout = if row.2 >= 18
        && has_table(connection, prefix, "decks")?
        && has_table(connection, prefix, "deck_config")?
        && has_table(connection, prefix, "notetypes")?
    {
        Layout::Normalized
    } else {
        Layout::Legacy
    };
    Ok(ColMeta {
        crt: row.0,
        usn: i32::try_from(row.1).unwrap_or_default(),
        layout,
        load_balancer,
    })
}

fn decode_json(
    text: Option<String>,
    label: &str,
) -> Result<Value, FormatError> {
    let Some(contents) = text else {
        return Ok(Value::Object(Map::new()));
    };
    if contents.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(&contents)
        .map_err(json_error(format!("invalid collection {label} JSON")))
}

pub(super) fn read_json_column(
    connection: &Connection,
    prefix: &str,
    column: &str,
) -> Result<Value, FormatError> {
    let sql = format!("SELECT {column} FROM {prefix}.col WHERE id = 1");
    let value: Option<SqlValue> = connection
        .query_row(&sql, [], |row| row.get(0))
        .optional()
        .map_err(db_error(format!("cannot read {prefix} {column}")))?
        .flatten();
    match value {
        Some(SqlValue::Text(text)) => decode_json(Some(text), column),
        Some(SqlValue::Blob(bytes)) => serde_json::from_slice(&bytes)
            .map_err(json_error(format!("invalid {column} JSON"))),
        _ => Ok(Value::Object(Map::new())),
    }
}

pub(super) fn read_metadata(
    connection: &Connection,
    prefix: &str,
    col: ColMeta,
) -> Result<Metadata, FormatError> {
    let mut metadata = Metadata::default();
    metadata.presets = read_presets(connection, prefix, col, &mut metadata)?;
    metadata.decks = read_decks(connection, prefix, col, &mut metadata)?;
    metadata.models = read_models(connection, prefix, col)?;
    metadata.model_mtimes = metadata
        .models
        .iter()
        .map(|model| (model.id, raw_stamps(model.raw_json.as_deref()).1))
        .collect();
    Ok(metadata)
}

fn preset_entries(json: &Value) -> Result<Vec<(String, Value)>, FormatError> {
    let object = as_object(json, "deck config")?;
    if object.keys().any(|key| key.parse::<i64>().is_ok()) {
        return Ok(object.into_iter().collect());
    }
    if object.contains_key("id") || object.contains_key("name") {
        return Ok(vec![(
            object
                .get("id")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                .to_string(),
            Value::Object(object),
        )]);
    }
    Ok(Vec::new())
}

fn read_presets(
    connection: &Connection,
    prefix: &str,
    col: ColMeta,
    metadata: &mut Metadata,
) -> Result<Vec<DeckPreset>, FormatError> {
    let mut presets = Vec::new();
    if col.layout == Layout::Legacy {
        let json = read_json_column(connection, prefix, "dconf")?;
        for (key, value) in preset_entries(&json)? {
            let id = entry_id(&key, &value, "deck config")?;
            let mut preset =
                ranki_storage::preset_from_json(id, &value, col.load_balancer);
            if let Some(hex) =
                value.get("_rankiRawConfig").and_then(Value::as_str)
                && let Some(bytes) = ranki_model::decode_hex(hex)
            {
                preset.raw = bytes;
            }
            presets.push(preset);
        }
    } else if has_table(connection, prefix, "deck_config")? {
        let sql = format!(
            "SELECT id, name, mtime_secs, usn, config FROM {prefix}.deck_config ORDER BY id"
        );
        let mut statement = connection
            .prepare(&sql)
            .map_err(db_error("cannot read package deck presets"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Vec<u8>>(4)?,
                ))
            })
            .map_err(db_error("cannot read package deck presets"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error("cannot read package deck presets"))?;
        for (id, name, mtime, usn, config) in rows {
            let _ = metadata.preset_blobs.insert(id, config.clone());
            let mut preset = ranki_storage::preset_from_proto(
                id,
                name,
                mtime,
                i32::try_from(usn).unwrap_or_default(),
                &config,
                col.load_balancer,
            );
            if !preset.raw.is_empty() {
                let mut entry = ranki_storage::preset_to_json(&preset);
                if let Some(object) = entry.as_object_mut() {
                    let _ = object.insert(
                        "_rankiRawConfig".to_owned(),
                        json!(ranki_model::encode_hex(&preset.raw)),
                    );
                    preset.raw_json = serde_json::to_string(&entry).ok();
                }
            }
            presets.push(preset);
        }
    }
    presets.sort_unstable_by_key(|preset| preset.id);
    Ok(presets)
}

fn read_decks(
    connection: &Connection,
    prefix: &str,
    col: ColMeta,
    metadata: &mut Metadata,
) -> Result<Vec<EffectiveDeck>, FormatError> {
    let mut decks = Vec::new();
    if col.layout == Layout::Legacy {
        let json = read_json_column(connection, prefix, "decks")?;
        for (key, value) in as_object(&json, "decks")? {
            let id = entry_id(&key, &value, "deck")?;
            let deck = ranki_storage::deck_from_json(id, &value);
            let (_, kind) = ranki_storage::deck_to_proto(&deck);
            let _ = metadata.kind_blobs.insert(id, kind);
            decks.push(deck);
        }
    } else if has_table(connection, prefix, "decks")? {
        let sql = format!(
            "SELECT id, name, common, kind FROM {prefix}.decks ORDER BY id"
        );
        let mut statement = connection
            .prepare(&sql)
            .map_err(db_error("cannot read package decks"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })
            .map_err(db_error("cannot read package decks"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error("cannot read package decks"))?;
        for (id, name, common, kind) in rows {
            let _ = metadata.kind_blobs.insert(id, kind.clone());
            let _ = metadata.common_blobs.insert(id, common.clone());
            decks.push(ranki_storage::deck_from_proto(
                id, &name, &common, &kind,
            ));
        }
    }
    decks.sort_unstable_by_key(|deck| deck.id);
    Ok(decks)
}

fn read_models(
    connection: &Connection,
    prefix: &str,
    col: ColMeta,
) -> Result<Vec<NoteModel>, FormatError> {
    if col.layout == Layout::Legacy {
        let sql = format!("SELECT models FROM {prefix}.col WHERE id = 1");
        let stored: Option<SqlValue> = connection
            .query_row(&sql, [], |row| row.get(0))
            .optional()
            .map_err(db_error("cannot read package note types"))?
            .flatten();
        let json = match stored {
            Some(SqlValue::Text(text)) => text,
            Some(SqlValue::Blob(bytes)) => {
                String::from_utf8_lossy(&bytes).into_owned()
            }
            _ => String::new(),
        };
        ranki_storage::models_from_json(&json).map_err(|error| {
            FormatError::with_source("cannot decode note types", error)
        })
    } else if has_table(connection, prefix, "notetypes")? {
        ranki_storage::models_from_tables_with_prefix(connection, prefix)
            .map_err(|error| {
                FormatError::with_source("cannot decode note types", error)
            })
    } else {
        Ok(Vec::new())
    }
}

pub(super) fn read_source_blobs(
    connection: &Connection,
    layout: Layout,
) -> Result<SourceBlobs, FormatError> {
    let mut blobs = SourceBlobs::default();
    if layout != Layout::Normalized
        || !has_table(connection, "incoming", "templates")?
    {
        return Ok(blobs);
    }
    let mut statement = connection
        .prepare(
            "SELECT ntid, ord, config FROM incoming.templates ORDER BY ntid, ord",
        )
        .map_err(db_error("cannot read package templates"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(db_error("cannot read package templates"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package templates"))?;
    for (ntid, ord, config) in rows {
        let _ = blobs.template_blobs.insert((ntid, ord), config);
    }
    Ok(blobs)
}

fn as_object(
    value: &Value,
    label: &str,
) -> Result<Map<String, Value>, FormatError> {
    value.as_object().cloned().ok_or_else(|| {
        FormatError::new(format!("{label} must be a JSON object"))
    })
}

fn entry_id(key: &str, value: &Value, label: &str) -> Result<i64, FormatError> {
    if let Some(id) = value.get("id").and_then(Value::as_i64) {
        return Ok(id);
    }
    key.parse::<i64>().map_err(|_| {
        FormatError::new(format!("invalid {label} identifier '{key}'"))
    })
}
