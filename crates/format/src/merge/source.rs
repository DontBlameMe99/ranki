use std::collections::BTreeMap;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::types::Value as SqlValue;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use ranki_model::DeckPreset;

use crate::FormatError;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;
use crate::error::json_error;

use super::ColMeta;
use super::Layout;
use super::Metadata;
use super::TemplateBlobMap;
use super::has_table;
use super::raw_stamps;

pub(super) fn read_col_meta(
    connection: &Connection,
    prefix: &str,
) -> Result<ColMeta, FormatError> {
    let sql = format!("SELECT crt, usn, ver FROM {prefix}.col WHERE id = 1");
    let row = connection
        .query_row(&sql, [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .optional()
        .map_err(db_error(format!(
            "cannot read {prefix} collection metadata"
        )))?
        .ok_or_else(|| {
            FormatError::new(format!("{prefix} collection has no metadata row"))
        })?;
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
        usn: i32::try_from(row.1)
            .map_err(|_| FormatError::new("collection usn out of range"))?,
        layout,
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
    let mut reader = MetadataReader {
        connection,
        prefix,
        col,
        metadata: Metadata::default(),
    };
    reader.read_presets()?;
    reader.read_decks()?;
    reader.read_models()?;
    let mut metadata = reader.metadata;
    metadata.model_mtimes = metadata
        .models
        .iter()
        .map(|model| (model.id, raw_stamps(model.raw_json.as_deref()).1))
        .collect();
    Ok(metadata)
}

struct MetadataReader<'a> {
    connection: &'a Connection,
    prefix: &'a str,
    col: ColMeta,
    metadata: Metadata,
}

struct PresetEntry {
    key: String,
    value: Value,
}

struct PresetRow {
    id: i64,
    name: String,
    mtime: i64,
    usn: i64,
    config: Vec<u8>,
}

fn preset_entries(json: &Value) -> Result<Vec<PresetEntry>, FormatError> {
    let object = as_object(json, "deck config")?;
    if object.keys().any(|key| key.parse::<i64>().is_ok()) {
        return Ok(object
            .into_iter()
            .map(|(key, value)| PresetEntry { key, value })
            .collect());
    }
    if object.contains_key("id") || object.contains_key("name") {
        let key = object
            .get("id")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .to_string();
        return Ok(vec![PresetEntry {
            key,
            value: Value::Object(object),
        }]);
    }
    Ok(Vec::new())
}

fn apply_legacy_raw_config(preset: &mut DeckPreset, value: &Value) {
    let Some(hex) = value.get("_rankiRawConfig").and_then(Value::as_str) else {
        return;
    };
    let Some(bytes) = ranki_model::decode_hex(hex) else {
        return;
    };
    preset.raw = bytes;
}

fn decode_proto_preset(row: PresetRow) -> Result<DeckPreset, FormatError> {
    let PresetRow {
        id,
        name,
        mtime,
        usn: raw_usn,
        config,
    } = row;
    let usn = i32::try_from(raw_usn)
        .map_err(|_| FormatError::new("preset usn out of range"))?;
    let mut preset =
        ranki_storage::preset_from_proto(ranki_storage::StoredPreset {
            id,
            name,
            mtime_secs: mtime,
            usn,
            bytes: &config,
        });
    enrich_proto_raw_json(&mut preset);
    Ok(preset)
}

fn enrich_proto_raw_json(preset: &mut DeckPreset) {
    if preset.raw.is_empty() {
        return;
    }
    let mut entry = ranki_storage::preset_to_json(preset);
    let Some(object) = entry.as_object_mut() else {
        return;
    };
    let _ = object.insert(
        "_rankiRawConfig".to_owned(),
        json!(ranki_model::encode_hex(&preset.raw)),
    );
    preset.raw_json = serde_json::to_string(&entry).ok();
}

impl MetadataReader<'_> {
    fn read_presets(&mut self) -> Result<(), FormatError> {
        if self.col.layout == Layout::Legacy {
            self.read_legacy_presets()?;
        } else if has_table(self.connection, self.prefix, "deck_config")? {
            self.read_proto_presets()?;
        }
        self.metadata
            .presets
            .sort_unstable_by_key(|preset| preset.id);
        Ok(())
    }

    fn read_legacy_presets(&mut self) -> Result<(), FormatError> {
        let json = read_json_column(self.connection, self.prefix, "dconf")?;
        for entry in preset_entries(&json)? {
            let id = entry_id(&entry.key, &entry.value, "deck config")?;
            let mut preset = ranki_storage::preset_from_json(id, &entry.value);
            apply_legacy_raw_config(&mut preset, &entry.value);
            self.metadata.presets.push(preset);
        }
        Ok(())
    }

    fn read_proto_presets(&mut self) -> Result<(), FormatError> {
        let sql = format!(
            "SELECT id, name, mtime_secs, usn, config FROM {}.deck_config ORDER BY id",
            self.prefix
        );
        let rows = self.connection.query_all(
            Query::new(&sql, "cannot read package deck presets"),
            |row| {
                Ok(PresetRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    mtime: row.get(2)?,
                    usn: row.get(3)?,
                    config: row.get(4)?,
                })
            },
        )?;
        for row in rows {
            let _ = self
                .metadata
                .preset_blobs
                .insert(row.id, row.config.clone());
            let preset = decode_proto_preset(row)?;
            self.metadata.presets.push(preset);
        }
        Ok(())
    }

    fn read_decks(&mut self) -> Result<(), FormatError> {
        if self.col.layout == Layout::Legacy {
            self.read_legacy_decks()?;
        } else if has_table(self.connection, self.prefix, "decks")? {
            self.read_proto_decks()?;
        }
        self.metadata.decks.sort_unstable_by_key(|deck| deck.id);
        Ok(())
    }

    fn read_legacy_decks(&mut self) -> Result<(), FormatError> {
        let json = read_json_column(self.connection, self.prefix, "decks")?;
        for (key, value) in as_object(&json, "decks")? {
            let id = entry_id(&key, &value, "deck")?;
            let deck = ranki_storage::deck_from_json(id, &value);
            let (_, kind) = ranki_storage::deck_to_proto(&deck);
            let _ = self.metadata.kind_blobs.insert(id, kind);
            self.metadata.decks.push(deck);
        }
        Ok(())
    }

    fn read_proto_decks(&mut self) -> Result<(), FormatError> {
        let sql = format!(
            "SELECT id, name, common, kind FROM {}.decks ORDER BY id",
            self.prefix
        );
        let rows = self.connection.query_all(
            Query::new(&sql, "cannot read package decks"),
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            },
        )?;
        for (id, name, common, kind) in rows {
            let _ = self.metadata.kind_blobs.insert(id, kind.clone());
            let _ = self.metadata.common_blobs.insert(id, common.clone());
            let deck =
                ranki_storage::deck_from_proto(ranki_storage::StoredDeck {
                    id,
                    name: &name,
                    common: &common,
                    kind: &kind,
                });
            self.metadata.decks.push(deck);
        }
        Ok(())
    }

    fn read_models(&mut self) -> Result<(), FormatError> {
        if self.col.layout == Layout::Legacy {
            self.read_legacy_models()?;
        } else if has_table(self.connection, self.prefix, "notetypes")? {
            self.read_table_models()?;
        }
        Ok(())
    }

    fn read_legacy_models(&mut self) -> Result<(), FormatError> {
        let sql =
            format!("SELECT models FROM {}.col WHERE id = 1", self.prefix);
        let stored: Option<SqlValue> = self
            .connection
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
        self.metadata.models =
            ranki_storage::models_from_json(&json).map_err(|error| {
                FormatError::with_source("cannot decode note types", error)
            })?;
        Ok(())
    }

    fn read_table_models(&mut self) -> Result<(), FormatError> {
        self.metadata.models = ranki_storage::models_from_tables_with_prefix(
            self.connection,
            self.prefix,
        )
        .map_err(|error| {
            FormatError::with_source("cannot decode note types", error)
        })?;
        Ok(())
    }
}

pub(super) fn read_source_blobs(
    connection: &Connection,
    layout: Layout,
) -> Result<TemplateBlobMap, FormatError> {
    let mut blobs = BTreeMap::new();
    if layout != Layout::Normalized
        || !has_table(connection, "incoming", "templates")?
    {
        return Ok(blobs);
    }
    let rows = connection.query_all(
        Query::new(
            "SELECT ntid, ord, config FROM incoming.templates ORDER BY ntid, ord",
            "cannot read package templates",
        ),
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        },
    )?;
    for (ntid, ord, config) in rows {
        let _ = blobs.insert((ntid, ord), config);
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
