//! Rewriting the media references of a package collection after the media
//! files are renamed.

use std::collections::HashMap;
use std::str;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::FormatError;
use crate::error::db_error;
use crate::error::json_error;
use crate::media::MediaRename;
use crate::media::ReferenceMatcher;
use crate::media::sha1_bytes;

pub fn rewrite_note_media(
    connection: &Connection,
    renames: &[MediaRename],
) -> Result<(), FormatError> {
    if renames.is_empty() {
        return Ok(());
    }
    let matcher = ReferenceMatcher::new(renames);
    let sort_fields = model_sort_indexes(connection)?;
    let mut statement = connection
        .prepare("SELECT id, mid, flds FROM notes")
        .map_err(db_error("cannot read package notes"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(db_error("cannot read package notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package notes"))?;
    drop(statement);
    let mut update = connection
        .prepare(
            "UPDATE notes SET flds = ?1, sfld = ?2, csum = ?3 WHERE id = ?4",
        )
        .map_err(db_error("cannot rewrite package notes"))?;
    for (id, model_id, fields) in rows {
        let rewritten = fields
            .split('\u{001f}')
            .map(|field| matcher.rewrite(field).into_owned())
            .collect::<Vec<_>>();
        if rewritten.join("\u{001f}") == fields {
            continue;
        }
        let first = rewritten.first().map_or("", String::as_str);
        let sort_index =
            sort_fields.get(&model_id).copied().unwrap_or_default();
        let sort_field =
            rewritten.get(sort_index).map_or_else(String::new, |field| {
                ranki_storage::strip_html_preserving_media_filenames(field)
            });
        let checksum = checksum_value(
            &ranki_storage::strip_html_preserving_media_filenames(first),
        );
        update
            .execute(params![
                rewritten.join("\u{001f}"),
                sort_field,
                checksum,
                id
            ])
            .map_err(db_error("cannot rewrite package notes"))?;
    }
    rewrite_models(connection, &matcher)?;
    Ok(())
}

#[expect(
    clippy::excessive_nesting,
    reason = "model metadata rewrite follows fixed nested JSON fields"
)]
fn rewrite_models(
    connection: &Connection,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
    let raw: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read package note types"))?;
    let Some(stored) = raw else {
        return rewrite_table_blobs(connection, matcher);
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&stored) else {
        return rewrite_table_blobs(connection, matcher);
    };
    let Some(models) = value.as_object_mut() else {
        return rewrite_table_blobs(connection, matcher);
    };
    for model in models.values_mut() {
        let css_text = model
            .get("css")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if let Some(current_css) = css_text {
            let rewritten = matcher.rewrite_css(&current_css);
            if rewritten.as_ref() != current_css
                && let Some(object) = model.as_object_mut()
            {
                let _ = object.insert(
                    "css".to_owned(),
                    Value::from(rewritten.into_owned()),
                );
            }
        }
        let template_values =
            model.get("tmpls").and_then(Value::as_array).cloned();
        if let Some(current_templates) = template_values {
            for (index, template) in current_templates.iter().enumerate() {
                for key in ["qfmt", "afmt", "bqfmt", "bafmt"] {
                    let template_text =
                        template.get(key).and_then(Value::as_str);
                    if let Some(current_text) = template_text {
                        let rewritten = matcher.rewrite_css(current_text);
                        if rewritten.as_ref() != current_text
                            && let Some(target) = model
                                .get_mut("tmpls")
                                .and_then(Value::as_array_mut)
                                .and_then(|items| items.get_mut(index))
                                .and_then(Value::as_object_mut)
                        {
                            let _ = target.insert(
                                key.to_owned(),
                                Value::from(rewritten.into_owned()),
                            );
                        }
                    }
                }
            }
        }
    }
    let encoded = serde_json::to_string(&value)
        .map_err(json_error("cannot encode note types"))?;
    if encoded != stored {
        connection
            .execute(
                "UPDATE col SET models = ?1 WHERE id = 1",
                params![encoded],
            )
            .map_err(db_error("cannot rewrite note type media references"))?;
    }
    rewrite_table_blobs(connection, matcher)
}

#[expect(
    clippy::excessive_nesting,
    reason = "config table rewrites follow a fixed shape"
)]
fn rewrite_table_blobs(
    connection: &Connection,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
    let has_notetypes: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notetypes')",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect note type tables"))?;
    if has_notetypes {
        let rows = query_blobs(connection, "SELECT id, config FROM notetypes")?;
        for (keys, blob) in rows {
            let rewritten = rewrite_protobuf_strings(&blob, &[3], matcher);
            if rewritten != blob {
                connection
                    .execute(
                        "UPDATE notetypes SET config = ?1 WHERE id = ?2",
                        params![
                            rewritten,
                            keys.first().copied().unwrap_or_default()
                        ],
                    )
                    .map_err(db_error("cannot rewrite note type config"))?;
            }
        }
    }
    let has_templates: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'templates')",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect template tables"))?;
    if has_templates {
        let rows =
            query_blobs(connection, "SELECT ntid, ord, config FROM templates")?;
        for (keys, blob) in rows {
            let rewritten = rewrite_protobuf_strings(&blob, &[1, 2], matcher);
            if rewritten != blob {
                connection
                    .execute(
                        "UPDATE templates SET config = ?1 WHERE ntid = ?2 AND ord = ?3",
                        params![
                            rewritten,
                            keys.first().copied().unwrap_or_default(),
                            keys.get(1).copied().unwrap_or_default()
                        ],
                    )
                    .map_err(db_error("cannot rewrite template config"))?;
            }
        }
    }
    Ok(())
}

type BlobRow = (Vec<i64>, Vec<u8>);

fn query_blobs(
    connection: &Connection,
    sql: &str,
) -> Result<Vec<BlobRow>, FormatError> {
    let mut statement = connection
        .prepare(sql)
        .map_err(db_error("cannot read note type config"))?;
    let columns = statement.column_count();
    statement
        .query_map([], |row| {
            let keys = (0..columns.saturating_sub(1))
                .filter_map(|index| {
                    row.get::<_, Option<i64>>(index).ok().flatten()
                })
                .collect();
            let blob =
                match row.get::<_, SqlValue>(columns.saturating_sub(1))? {
                    SqlValue::Blob(bytes) => bytes,
                    SqlValue::Null
                    | SqlValue::Integer(_)
                    | SqlValue::Real(_)
                    | SqlValue::Text(_) => Vec::new(),
                };
            Ok((keys, blob))
        })
        .map_err(db_error("cannot read note type config"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read note type config"))
}

#[expect(
    clippy::excessive_nesting,
    reason = "protobuf fields have a fixed set of wire types"
)]
fn rewrite_protobuf_strings(
    bytes: &[u8],
    fields: &[u32],
    matcher: &ReferenceMatcher,
) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        let Some((tag, after_tag)) = read_protobuf_varint(bytes, cursor) else {
            return bytes.to_vec();
        };
        output.extend_from_slice(
            bytes.get(cursor..after_tag).unwrap_or_default(),
        );
        cursor = after_tag;
        let field = tag >> 3;
        match tag & 0x07 {
            0 => {
                let Some((_, next)) = read_protobuf_varint(bytes, cursor)
                else {
                    return bytes.to_vec();
                };
                output.extend_from_slice(
                    bytes.get(cursor..next).unwrap_or_default(),
                );
                cursor = next;
            }
            1 | 5 => {
                let width =
                    usize::from(tag & 0x07 == 1).checked_mul(8).unwrap_or(4);
                let Some(end) = cursor.checked_add(width) else {
                    return bytes.to_vec();
                };
                let Some(slice) = bytes.get(cursor..end) else {
                    return bytes.to_vec();
                };
                output.extend_from_slice(slice);
                cursor = end;
            }
            2 => {
                let Some((raw_length, after_length)) =
                    read_protobuf_varint(bytes, cursor)
                else {
                    return bytes.to_vec();
                };
                let Ok(length) = usize::try_from(raw_length) else {
                    return bytes.to_vec();
                };
                let Some(end) = after_length.checked_add(length) else {
                    return bytes.to_vec();
                };
                let Some(value) = bytes.get(after_length..end) else {
                    return bytes.to_vec();
                };
                if fields.contains(&u32::try_from(field).unwrap_or_default())
                    && let Ok(text) = str::from_utf8(value)
                {
                    let rewritten = matcher.rewrite_css(text);
                    append_protobuf_varint(&mut output, rewritten.len() as u64);
                    output.extend_from_slice(rewritten.as_bytes());
                } else {
                    output.extend_from_slice(
                        bytes.get(cursor..after_length).unwrap_or_default(),
                    );
                    output.extend_from_slice(value);
                }
                cursor = end;
            }
            _ => return bytes.to_vec(),
        }
    }
    output
}

fn read_protobuf_varint(
    bytes: &[u8],
    mut cursor: usize,
) -> Option<(u64, usize)> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let byte = *bytes.get(cursor)?;
        cursor = cursor.checked_add(1)?;
        value =
            value.checked_add(u64::from(byte & 0x7F).checked_shl(shift)?)?;
        if byte & 0x80 == 0 {
            return Some((value, cursor));
        }
        shift = shift.checked_add(7)?;
    }
}

fn append_protobuf_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push(u8::try_from(value & 0x7F).unwrap_or_default() | 0x80);
        value >>= 7;
    }
    bytes.push(u8::try_from(value & 0x7F).unwrap_or_default());
}

#[expect(
    clippy::excessive_nesting,
    reason = "model metadata has a fixed set of representations"
)]
fn model_sort_indexes(
    connection: &Connection,
) -> Result<HashMap<i64, usize>, FormatError> {
    let mut indexes = HashMap::new();
    let raw: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read package note types"))?;
    if let Some(stored) = raw
        && let Ok(Value::Object(object)) =
            serde_json::from_str::<Value>(&stored)
    {
        for (key, model) in object {
            if let Ok(id) = key.parse::<i64>()
                && let Some(index) = model.get("sortf").and_then(Value::as_i64)
                && index >= 0
            {
                let _ = indexes
                    .insert(id, usize::try_from(index).unwrap_or_default());
            }
        }
    }
    if !indexes.is_empty() {
        return Ok(indexes);
    }
    let exists: i64 = connection
        .query_row(
            "SELECT (EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notetypes'))
             + (EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'fields'))
             + (EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'templates'))",
            [],
            |row| row.get(0),
        )
        .map_err(db_error("cannot inspect package note types"))?;
    if exists == 3
        && let Ok(models) =
            ranki_storage::models_from_tables_with_prefix(connection, "main")
    {
        for model in models {
            let _ =
                indexes.insert(model.id, usize::from(model.sort_field_index));
        }
    }
    Ok(indexes)
}

fn checksum_value(field: &str) -> i64 {
    let digest = sha1_bytes(field.as_bytes());
    let unsigned = u32::from_be_bytes([
        digest.first().copied().unwrap_or_default(),
        digest.get(1).copied().unwrap_or_default(),
        digest.get(2).copied().unwrap_or_default(),
        digest.get(3).copied().unwrap_or_default(),
    ]);
    i64::from(unsigned)
}
