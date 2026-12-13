//! Writing the merged collection metadata back into the target database.

use rusqlite::OptionalExtension;
use rusqlite::Transaction;
use rusqlite::params;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use ranki_model::DeckPreset;

use crate::FormatError;
use crate::error::db_error;
use crate::schema::encode_json;
use ranki_storage::append_varint;
use ranki_storage::read_varint;

use super::Layout;
use super::MergeState;
use super::Metadata;
use super::raw_stamps;
use super::source::read_col_meta;
use super::source::read_json_column;

pub(super) fn write_col_stamp(
    transaction: &Transaction<'_>,
    state: &MergeState,
) -> Result<(), FormatError> {
    let now_ms = state
        .now_secs
        .checked_mul(1000)
        .ok_or_else(|| FormatError::new("collection timestamp overflow"))?;
    let (previous_mod, previous_scm): (i64, i64) = transaction
        .query_row("SELECT mod, scm FROM col WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .map_err(db_error("cannot read collection timestamps"))?;
    let modified = now_ms.max(previous_mod.saturating_add(1));
    // The import writes decks, presets and note types, so the structure stamp
    // moves with them and the other copy replaces its collection instead of
    // waiting for changes that never arrive. It counts from its own previous
    // value, which a collection can hold ahead of the clock.
    let schema = now_ms.max(previous_scm.saturating_add(1));
    transaction
        .execute(
            "UPDATE main.col SET mod = ?, scm = ?, usn = ? WHERE id = 1",
            params![modified, schema, state.usn],
        )
        .map_err(db_error("cannot update collection timestamps"))
        .map(|_| ())
}

pub(super) fn write_metadata(
    transaction: &Transaction<'_>,
    metadata: &Metadata,
    state: &MergeState,
) -> Result<(), FormatError> {
    let layout = read_col_meta(transaction, "main")?.layout;
    if layout == Layout::Normalized {
        write_normalized_metadata(transaction, metadata, state)
    } else {
        write_legacy_metadata(transaction, metadata, state)
    }
}

fn write_legacy_metadata(
    transaction: &Transaction<'_>,
    metadata: &Metadata,
    state: &MergeState,
) -> Result<(), FormatError> {
    let mut presets = Map::new();
    for preset in &metadata.presets {
        let _ = presets.insert(
            preset.id.to_string(),
            ranki_storage::preset_to_json(preset),
        );
    }
    let mut decks = Map::new();
    for deck in &metadata.decks {
        let mut entry = ranki_storage::deck_to_json(deck);
        if let Some(object) = entry.as_object_mut() {
            let _ = object.insert("id".to_owned(), json!(deck.id));
        }
        let _ = decks.insert(deck.id.to_string(), entry);
    }
    let models = ranki_storage::models_to_json(&metadata.models);
    let conf = read_json_column(transaction, "main", "conf")?;
    let mut tags = read_json_column(transaction, "main", "tags")?;
    let incoming_tags = read_json_column(transaction, "incoming", "tags")?;
    if let (Some(object), Some(incoming)) =
        (tags.as_object_mut(), incoming_tags.as_object())
    {
        for name in incoming.keys() {
            let _ = object
                .entry(name.clone())
                .or_insert_with(|| json!(state.usn));
        }
    }
    transaction
        .execute(
            "UPDATE main.col SET conf = ?, models = ?, decks = ?, dconf = ?, tags = ? WHERE id = 1",
            params![
                encode_json(&conf)?,
                encode_json(&models)?,
                encode_json(&Value::Object(decks))?,
                encode_json(&Value::Object(presets))?,
                encode_json(&tags)?,
            ],
        )
        .map_err(db_error("cannot write collection metadata"))
        .map(|_| ())
}

fn write_normalized_metadata(
    transaction: &Transaction<'_>,
    metadata: &Metadata,
    state: &MergeState,
) -> Result<(), FormatError> {
    transaction
        .execute_batch(
            "DELETE FROM deck_config;
             DELETE FROM decks;
             DELETE FROM templates;
             DELETE FROM fields;
             DELETE FROM notetypes;",
        )
        .map_err(db_error("cannot clear normalized metadata"))?;
    transaction
        .execute("UPDATE main.col SET tags = '' WHERE id = 1", [])
        .map_err(db_error("cannot clear legacy tag JSON"))?;
    write_presets(transaction, metadata, state)?;
    write_decks(transaction, metadata, state)?;
    write_models(transaction, metadata, state)?;
    import_tag_rows(transaction, state)?;
    Ok(())
}

/// Copies the incoming tag registry into the target tags table. Rows from
/// a normalized source keep their usn and collapsed flag when no target
/// row stands in the way. A source row replaces an older target row. A
/// row this import just registered from a note (stamped with the import
/// usn) takes the source collapsed flag and keeps the import usn. Legacy
/// sources
/// carry only a usn per name in JSON, with no collapsed flag.
fn import_tag_rows(
    transaction: &Transaction<'_>,
    state: &MergeState,
) -> Result<(), FormatError> {
    if !super::has_table(transaction, "main", "tags")? {
        return Ok(());
    }
    let mut rows: Vec<(String, i64, i64)> = Vec::new();
    if super::has_table(transaction, "incoming", "tags")? {
        let mut statement = transaction
            .prepare_cached("SELECT tag, usn, collapsed FROM incoming.tags")
            .map_err(db_error("cannot read imported tag rows"))?;
        let read = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(db_error("cannot read imported tag rows"))?;
        for row in read {
            rows.push(row.map_err(db_error("cannot read imported tag rows"))?);
        }
    } else {
        let tags = read_json_column(transaction, "incoming", "tags")?;
        if let Some(object) = tags.as_object() {
            for (name, value) in object {
                rows.push((
                    name.clone(),
                    value.as_i64().unwrap_or_else(|| i64::from(state.usn)),
                    0,
                ));
            }
        }
    }
    if rows.is_empty() {
        return Ok(());
    }
    let mut insert = transaction
        .prepare_cached(
            "INSERT OR REPLACE INTO tags (tag, usn, collapsed) VALUES (?1, ?2, ?3)",
        )
        .map_err(db_error("cannot write imported tag rows"))?;
    for (tag, usn, collapsed) in rows {
        let current: Option<i64> = transaction
            .query_row(
                "SELECT usn FROM main.tags WHERE tag = ?1",
                [&tag],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error("cannot read target tag rows"))?;
        if current == Some(i64::from(state.usn)) {
            // Canonify stamped this row during the import, after the
            // source row was written. Take the source collapsed flag and
            // keep the import usn.
            insert
                .execute(params![tag, state.usn, collapsed])
                .map_err(db_error("cannot write imported tag rows"))?;
            continue;
        }
        if current.is_some_and(|held| usn <= held) {
            continue;
        }
        insert
            .execute(params![tag, usn, collapsed])
            .map_err(db_error("cannot write imported tag rows"))?;
    }
    Ok(())
}

fn write_presets(
    transaction: &Transaction<'_>,
    metadata: &Metadata,
    state: &MergeState,
) -> Result<(), FormatError> {
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO deck_config (id, name, mtime_secs, usn, config)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .map_err(db_error("cannot write imported deck preset"))?;
    for preset in &metadata.presets {
        let config = write_preset_config(preset, metadata, state);
        statement
            .execute(params![
                preset.id,
                preset.name,
                if state.changed_presets.contains(&preset.id) {
                    state.now_secs
                } else {
                    preset.mtime_secs
                },
                state.usn,
                config,
            ])
            .map_err(db_error("cannot write imported deck preset"))?;
    }
    Ok(())
}

fn write_decks(
    transaction: &Transaction<'_>,
    metadata: &Metadata,
    state: &MergeState,
) -> Result<(), FormatError> {
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO decks (id, name, mtime_secs, usn, common, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(db_error("cannot write imported deck"))?;
    for deck in &metadata.decks {
        let (generated_common, generated_kind) =
            ranki_storage::deck_to_proto(deck);
        let common = metadata
            .common_blobs
            .get(&deck.id)
            .cloned()
            .unwrap_or(generated_common);
        let from_blob = metadata.kind_blobs.get(&deck.id).and_then(|blob| {
            overlay_normal_kind(blob, &generated_kind, deck.preset_id)
        });
        let kind = from_blob.unwrap_or(generated_kind);
        statement
            .execute(params![
                deck.id,
                ranki_storage::encode_deck_name(&deck.name),
                state.now_secs,
                state.usn,
                common,
                kind,
            ])
            .map_err(db_error("cannot write imported deck"))?;
    }
    Ok(())
}

fn write_models(
    transaction: &Transaction<'_>,
    metadata: &Metadata,
    state: &MergeState,
) -> Result<(), FormatError> {
    let mut update = transaction
        .prepare_cached(
            "UPDATE templates SET config = ?1 WHERE ntid = ?2 AND ord = ?3",
        )
        .map_err(db_error("cannot remap template target deck"))?;
    for model in &metadata.models {
        ranki_storage::insert_model_tables_for_import(
            transaction,
            model,
            if state.changed_models.contains(&model.id) {
                state
                    .accepted_mtimes
                    .get(&model.id)
                    .copied()
                    .unwrap_or(state.now_secs)
            } else {
                raw_stamps(model.raw_json.as_deref()).1
            },
            state.usn,
        )
        .map_err(|error| {
            FormatError::with_source("cannot write imported note type", error)
        })?;
        let range = (model.id, i64::MIN)..=(model.id, i64::MAX);
        for ((_, ord), blob) in metadata.template_blobs.range(range) {
            let applied = read_proto_varint(blob, 5)
                .and_then(|source| state.deck_map.get(&source).copied())
                .and_then(|mapped| replace_proto_varint(blob, 5, mapped))
                .unwrap_or_else(|| blob.clone());
            update
                .execute(params![applied, model.id, ord])
                .map_err(db_error("cannot remap template target deck"))?;
        }
    }
    Ok(())
}

fn overlay_normal_kind(
    kind: &[u8],
    generated: &[u8],
    preset_id: i64,
) -> Option<Vec<u8>> {
    let mut normal = read_proto_bytes(kind, 1)?;
    let generated_normal = read_proto_bytes(generated, 1)?;
    normal = set_proto_varint(&normal, 1, preset_id)?;
    for field in [2_u32, 3, 5, 6, 7, 8, 9, 10] {
        normal = match read_proto_varint(&generated_normal, field) {
            Some(value) => set_proto_varint(&normal, field, value)?,
            None => remove_proto_field(&normal, field)?,
        };
    }
    normal = match read_proto_bytes(&generated_normal, 4) {
        Some(value) => set_proto_bytes(&normal, 4, value)?,
        None => remove_proto_field(&normal, 4)?,
    };
    replace_proto_bytes(kind, 1, normal)
}

pub(super) fn set_proto_varint(
    bytes: &[u8],
    field: u32,
    value: i64,
) -> Option<Vec<u8>> {
    if read_proto_varint(bytes, field).is_some() {
        return replace_proto_varint(bytes, field, value);
    }
    let mut result = bytes.to_vec();
    append_varint(&mut result, u64::from(field) << 3);
    append_varint(&mut result, u64::try_from(value).ok()?);
    Some(result)
}

fn set_proto_bytes(
    bytes: &[u8],
    field: u32,
    value: Vec<u8>,
) -> Option<Vec<u8>> {
    if read_proto_bytes(bytes, field).is_some() {
        return replace_proto_bytes(bytes, field, value);
    }
    let mut result = bytes.to_vec();
    append_varint(&mut result, (u64::from(field) << 3) | 2);
    append_varint(&mut result, u64::try_from(value.len()).ok()?);
    result.extend(value);
    Some(result)
}

pub(super) fn remove_proto_field(bytes: &[u8], wanted: u32) -> Option<Vec<u8>> {
    retain_proto_fields(bytes, |field| field != wanted)
}

fn skip_proto_field(
    bytes: &[u8],
    position: &mut usize,
    tag: u64,
) -> Option<u64> {
    match tag & 7 {
        0 => {
            let _ = read_varint(bytes, position)?;
        }
        1 => *position = position.checked_add(8)?,
        2 => {
            let size = usize::try_from(read_varint(bytes, position)?).ok()?;
            *position = position.checked_add(size)?;
        }
        5 => *position = position.checked_add(4)?,
        _ => return None,
    }
    if *position > bytes.len() {
        return None;
    }
    Some(tag >> 3)
}

fn retain_proto_fields(
    bytes: &[u8],
    keep: impl Fn(u32) -> bool,
) -> Option<Vec<u8>> {
    let mut result = Vec::new();
    let mut position = 0;
    while position < bytes.len() {
        let start = position;
        let tag = read_varint(bytes, &mut position)?;
        let field =
            u32::try_from(skip_proto_field(bytes, &mut position, tag)?).ok()?;
        if keep(field) {
            result.extend_from_slice(bytes.get(start..position)?);
        }
    }
    Some(result)
}

fn write_preset_config(
    preset: &DeckPreset,
    metadata: &Metadata,
    state: &MergeState,
) -> Vec<u8> {
    let original = metadata.preset_blobs.get(&preset.id);
    if !state.changed_presets.contains(&preset.id)
        && let Some(bytes) = original
    {
        return bytes.clone();
    }
    // `preset_to_proto` emits the unknown fields the preset captured at
    // read, so the generated blob carries them without double counting.
    ranki_storage::preset_to_proto(preset)
}

fn read_proto_bytes(bytes: &[u8], field: u32) -> Option<Vec<u8>> {
    let mut position = 0;
    while position < bytes.len() {
        let tag = read_varint(bytes, &mut position)?;
        if (tag >> 3, tag & 7) == (u64::from(field), 2) {
            let length =
                usize::try_from(read_varint(bytes, &mut position)?).ok()?;
            return bytes
                .get(position..position.checked_add(length)?)
                .map(<[u8]>::to_vec);
        }
        let _ = skip_proto_field(bytes, &mut position, tag)?;
    }
    None
}

fn replace_proto_bytes(
    bytes: &[u8],
    field: u32,
    value: Vec<u8>,
) -> Option<Vec<u8>> {
    let mut position = 0;
    while position < bytes.len() {
        let start = position;
        let tag = read_varint(bytes, &mut position)?;
        if (tag >> 3, tag & 7) == (u64::from(field), 2) {
            let length =
                usize::try_from(read_varint(bytes, &mut position)?).ok()?;
            position = position.checked_add(length)?;
            let mut tag_bytes = Vec::new();
            append_varint(&mut tag_bytes, (u64::from(field) << 3) | 2);
            append_varint(&mut tag_bytes, u64::try_from(value.len()).ok()?);
            let mut result = bytes.get(..start)?.to_vec();
            result.extend(tag_bytes);
            result.extend(value);
            result.extend_from_slice(bytes.get(position..)?);
            return Some(result);
        }
        let _ = skip_proto_field(bytes, &mut position, tag)?;
    }
    None
}

pub(super) fn read_proto_varint(bytes: &[u8], wanted: u32) -> Option<i64> {
    let mut position = 0;
    while position < bytes.len() {
        let tag = read_varint(bytes, &mut position)?;
        if (tag >> 3, tag & 7) == (u64::from(wanted), 0) {
            let value = read_varint(bytes, &mut position)?;
            return i64::try_from(value).ok();
        }
        let _ = skip_proto_field(bytes, &mut position, tag)?;
    }
    None
}

pub(super) fn replace_proto_varint(
    bytes: &[u8],
    wanted: u32,
    value: i64,
) -> Option<Vec<u8>> {
    let mut position = 0;
    while position < bytes.len() {
        let tag = read_varint(bytes, &mut position)?;
        let start = position;
        if (tag >> 3, tag & 7) == (u64::from(wanted), 0) {
            let _ = read_varint(bytes, &mut position)?;
            let mut replacement = Vec::new();
            append_varint(&mut replacement, u64::try_from(value).ok()?);
            let mut result = bytes.get(..start)?.to_vec();
            result.extend(replacement);
            result.extend_from_slice(bytes.get(position..)?);
            return Some(result);
        }
        let _ = skip_proto_field(bytes, &mut position, tag)?;
    }
    None
}
