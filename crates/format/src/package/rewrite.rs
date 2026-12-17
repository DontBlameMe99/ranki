use std::collections::HashMap;
use std::str;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use super::sql::table_exists;
use crate::FormatError;
use crate::error::Query;
use crate::error::QueryExt as _;
use crate::error::db_error;
use crate::error::json_error;
use crate::media::MediaRename;
use crate::media::ReferenceMatcher;
use crate::media::sha1_bytes;
use ranki_storage::append_varint;
use ranki_storage::read_varint;

pub fn rewrite_note_media(
    connection: &Connection,
    renames: &[MediaRename],
) -> Result<(), FormatError> {
    if renames.is_empty() {
        return Ok(());
    }
    let matcher = ReferenceMatcher::new(renames);
    let sort_fields = model_sort_indexes(connection)?;
    let rows = connection.query_all(
        Query::new(
            "SELECT id, mid, flds FROM notes",
            "cannot read package notes",
        ),
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let mut update = connection
        .prepare(
            "UPDATE notes SET flds = ?1, sfld = ?2, csum = ?3 WHERE id = ?4",
        )
        .map_err(db_error("cannot rewrite package notes"))?;
    for (id, model_id, fields) in rows {
        let rewritten = fields
            .split('\u{001f}')
            .map(|field| matcher.rewrite_css(field).into_owned())
            .collect::<Vec<_>>();
        if rewritten.join("\u{001f}") == fields {
            continue;
        }
        let first = rewritten.first().map_or("", String::as_str);
        let sort_index =
            sort_fields.get(&model_id).copied().unwrap_or_default();
        let first_stripped =
            ranki_storage::strip_html_preserving_media_filenames(first);
        let checksum = checksum_value(&first_stripped);
        let sort_field = if sort_index == 0 {
            first_stripped
        } else if let Some(field) = rewritten.get(sort_index) {
            ranki_storage::strip_html_preserving_media_filenames(field)
        } else {
            String::new()
        };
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
        rewrite_model(model, matcher);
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

fn rewrite_model(model: &mut Value, matcher: &ReferenceMatcher) {
    rewrite_model_css(model, matcher);
    rewrite_model_templates(model, matcher);
}

fn rewrite_model_css(model: &mut Value, matcher: &ReferenceMatcher) {
    let Some(current_css) =
        model.get("css").and_then(Value::as_str).map(str::to_owned)
    else {
        return;
    };
    let rewritten = matcher.rewrite_css(&current_css);
    if rewritten.as_ref() == current_css.as_str() {
        return;
    }
    if let Some(object) = model.as_object_mut() {
        let _ = object
            .insert("css".to_owned(), Value::from(rewritten.into_owned()));
    }
}

const TEMPLATE_KEYS: [&str; 4] = ["qfmt", "afmt", "bqfmt", "bafmt"];

struct TemplateChange {
    index: usize,
    key: &'static str,
    value: String,
}

fn template_changes(
    index: usize,
    template: &Value,
    matcher: &ReferenceMatcher,
) -> Vec<TemplateChange> {
    let mut changes = Vec::new();
    for key in TEMPLATE_KEYS {
        let Some(current_text) = template.get(key).and_then(Value::as_str)
        else {
            continue;
        };
        let rewritten = matcher.rewrite_css(current_text);
        if rewritten.as_ref() != current_text {
            changes.push(TemplateChange {
                index,
                key,
                value: rewritten.into_owned(),
            });
        }
    }
    changes
}

fn rewrite_model_templates(model: &mut Value, matcher: &ReferenceMatcher) {
    let Some(templates) = model.get("tmpls").and_then(Value::as_array) else {
        return;
    };
    let mut changes = Vec::new();
    for (index, template) in templates.iter().enumerate() {
        changes.extend(template_changes(index, template, matcher));
    }
    for change in changes {
        set_template_text(model, &change);
    }
}

fn set_template_text(model: &mut Value, change: &TemplateChange) {
    let Some(target) = model
        .get_mut("tmpls")
        .and_then(Value::as_array_mut)
        .and_then(|items| items.get_mut(change.index))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let _ =
        target.insert(change.key.to_owned(), Value::from(change.value.clone()));
}

fn rewrite_table_blobs(
    connection: &Connection,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
    if table_exists(connection, "notetypes")? {
        let rows = query_blobs(connection, "SELECT id, config FROM notetypes")?;
        rewrite_notetype_rows(connection, rows, matcher)?;
    }
    if table_exists(connection, "templates")? {
        let rows =
            query_blobs(connection, "SELECT ntid, ord, config FROM templates")?;
        rewrite_template_rows(connection, rows, matcher)?;
    }
    Ok(())
}

fn rewrite_notetype_rows(
    connection: &Connection,
    rows: Vec<BlobRow>,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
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
    Ok(())
}

fn rewrite_template_rows(
    connection: &Connection,
    rows: Vec<BlobRow>,
    matcher: &ReferenceMatcher,
) -> Result<(), FormatError> {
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
    Ok(())
}

type BlobRow = (Vec<i64>, Vec<u8>);

fn query_blobs(
    connection: &Connection,
    sql: &str,
) -> Result<Vec<BlobRow>, FormatError> {
    let columns = connection
        .prepare(sql)
        .map_err(db_error("cannot read note type config"))?
        .column_count();
    connection.query_all(
        Query::new(sql, "cannot read note type config"),
        |row| {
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
        },
    )
}

fn rewrite_protobuf_strings(
    bytes: &[u8],
    fields: &[u32],
    matcher: &ReferenceMatcher,
) -> Vec<u8> {
    ProtoOutput::new(bytes, fields, matcher)
        .rewrite_all()
        .unwrap_or_else(|| bytes.to_vec())
}

struct ProtoOutput<'a> {
    source: &'a [u8],
    position: usize,
    output: Vec<u8>,
    fields: &'a [u32],
    matcher: &'a ReferenceMatcher,
}

impl<'a> ProtoOutput<'a> {
    fn new(
        source: &'a [u8],
        fields: &'a [u32],
        matcher: &'a ReferenceMatcher,
    ) -> Self {
        Self {
            source,
            position: 0,
            output: Vec::with_capacity(source.len()),
            fields,
            matcher,
        }
    }

    fn rewrite_all(mut self) -> Option<Vec<u8>> {
        while self.position < self.source.len() {
            self.rewrite_field()?;
        }
        Some(self.output)
    }

    fn read_varint(&mut self) -> Option<u64> {
        read_varint(self.source, &mut self.position)
    }

    fn copy_from(&mut self, start: usize) -> Option<()> {
        let bytes = self.source.get(start..self.position)?;
        self.output.extend_from_slice(bytes);
        Some(())
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(length)?;
        let source = self.source;
        let value = source.get(self.position..end)?;
        self.position = end;
        Some(value)
    }

    fn rewrite_field(&mut self) -> Option<()> {
        let start = self.position;
        let tag = self.read_varint()?;
        self.copy_from(start)?;
        let field = u32::try_from(tag >> 3).unwrap_or_default();
        match tag & 0x07 {
            0 => self.skip_varint(),
            1 => self.copy_fixed(8),
            5 => self.copy_fixed(4),
            2 => self.rewrite_bytes_field(field),
            _ => None,
        }
    }

    fn skip_varint(&mut self) -> Option<()> {
        let start = self.position;
        let _ = self.read_varint()?;
        self.copy_from(start)
    }

    fn copy_fixed(&mut self, width: usize) -> Option<()> {
        let start = self.position;
        let _ = self.take(width)?;
        self.copy_from(start)
    }

    fn rewrite_bytes_field(&mut self, field: u32) -> Option<()> {
        let raw_start = self.position;
        let raw_length = self.read_varint()?;
        let length = usize::try_from(raw_length).ok()?;
        let after_length = self.position;
        let value = self.take(length)?;
        if self.fields.contains(&field)
            && let Ok(text) = str::from_utf8(value)
        {
            let rewritten = self.matcher.rewrite_css(text);
            append_varint(
                &mut self.output,
                u64::try_from(rewritten.len()).unwrap_or_default(),
            );
            self.output.extend_from_slice(rewritten.as_bytes());
            return Some(());
        }
        let raw = self.source.get(raw_start..after_length)?;
        self.output.extend_from_slice(raw);
        self.output.extend_from_slice(value);
        Some(())
    }
}

fn json_sort_indexes(stored: &str) -> HashMap<i64, usize> {
    let Ok(Value::Object(models)) = serde_json::from_str::<Value>(stored)
    else {
        return HashMap::new();
    };
    models
        .into_iter()
        .filter_map(|(key, model)| {
            let id = key.parse::<i64>().ok()?;
            let index = model.get("sortf").and_then(Value::as_i64)?;
            (index >= 0)
                .then(|| (id, usize::try_from(index).unwrap_or_default()))
        })
        .collect()
}

fn model_sort_indexes(
    connection: &Connection,
) -> Result<HashMap<i64, usize>, FormatError> {
    let raw: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read package note types"))?;
    let mut indexes = raw.as_deref().map(json_sort_indexes).unwrap_or_default();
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
        indexes.extend(
            models
                .into_iter()
                .map(|model| (model.id, usize::from(model.sort_field_index))),
        );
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
