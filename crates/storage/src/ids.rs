//! Id allocation, note type table writes and SQL placeholder helpers.

use crate::anki;
use crate::col::ColStamp;
use crate::conn::backend;
use crate::conn::column_exists;
use crate::conn::invalid;
use crate::records;
use crate::records::models_to_json;
use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::NoteModel;
use ranki_model::StoreError;
use rusqlite::Connection;
use rusqlite::params;
use serde_json::Map;
use serde_json::Value as Json;
use serde_json::json;
use std::slice;
use std::str;

pub fn fresh_id(conn: &Connection, table: &str) -> Result<Id, StoreError> {
    let highest: Option<Id> = conn
        .query_row(&format!("SELECT MAX(id) FROM {table}"), [], |row| {
            row.get(0)
        })
        .map_err(backend)?;
    let mut id = anki::next_id()?;
    if highest.is_some_and(|maximum| id <= maximum) {
        id = highest.unwrap_or(id).saturating_add(1);
    }
    let has_graves: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'graves')",
            [],
            |row| row.get(0),
        )
        .map_err(backend)?;
    loop {
        let exists: bool = conn
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"),
                [id],
                |row| row.get(0),
            )
            .map_err(backend)?;
        // An id with a grave is dead. Reusing it would let a later sync
        // deletion land on the live row that took the id.
        let graved: bool = if has_graves {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM graves WHERE oid = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(backend)?
        } else {
            false
        };
        if !exists && !graved {
            return Ok(id);
        }
        id = id
            .checked_add(1)
            .ok_or_else(|| invalid("id space exhausted"))?;
    }
}

pub fn fresh_revlog_id(
    conn: &Connection,
    preferred: Id,
) -> Result<Id, StoreError> {
    let highest: Option<Id> = conn
        .query_row("SELECT MAX(id) FROM revlog", [], |row| row.get(0))
        .map_err(backend)?;
    Ok(highest.map_or(preferred, |maximum| {
        preferred.max(maximum.saturating_add(1))
    }))
}

/// Allocates a deck id past every existing deck. `fresh_id` only checks
/// the notes table, so a new process at the same millisecond can
/// re-derive an id a deck already holds.
pub fn fresh_deck_id(
    conn: &Connection,
    existing: &[Deck],
    count: usize,
) -> Result<Id, StoreError> {
    let mut id = fresh_id(conn, "notes")?;
    if let Some(maximum) = existing.iter().map(|deck| deck.id).max()
        && id <= maximum
    {
        id = maximum
            .checked_add(1)
            .ok_or_else(|| invalid("id space exhausted"))?;
    }
    let has_graves: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'graves')",
            [],
            |row| row.get(0),
        )
        .map_err(backend)?;
    if has_graves {
        // Start past every graved id, not just past the first candidate:
        // hierarchy creation increments from here without rechecking.
        let graved_max: Option<Id> = conn
            .query_row("SELECT MAX(oid) FROM graves", [], |row| row.get(0))
            .map_err(backend)?;
        if let Some(maximum) = graved_max
            && id <= maximum
        {
            id = maximum
                .checked_add(1)
                .ok_or_else(|| invalid("id space exhausted"))?;
        }
    }
    if count > 1 {
        let last = i64::try_from(count.saturating_sub(1)).unwrap_or(i64::MAX);
        id.checked_add(last)
            .ok_or_else(|| invalid("id space exhausted"))?;
    }
    Ok(id)
}

pub fn fresh_model_id(
    conn: &Connection,
    existing: &[NoteModel],
) -> Result<Id, StoreError> {
    let mut id = fresh_id(conn, "notes")?;
    while existing.iter().any(|entry| entry.id == id) {
        id = id
            .checked_add(1)
            .ok_or_else(|| invalid("id space exhausted"))?;
    }
    Ok(id)
}

/// Adds one model to `col.models` JSON and returns the new document.
///
/// The installed entry carries the write stamp, matching the table layout
/// paths. Keeping the stored (mod, usn) pair would make sync skip the upload.
pub fn models_json_installing(
    json: &str,
    model: &NoteModel,
    stamp: &ColStamp,
) -> Result<String, StoreError> {
    let mut object: Map<String, Json> =
        serde_json::from_str(json).unwrap_or_default();
    if let Some(entry) = models_to_json(slice::from_ref(model)).as_object() {
        object.extend(entry.clone());
    }
    if let Some(entry) = object
        .get_mut(&model.id.to_string())
        .and_then(Json::as_object_mut)
    {
        let _ = entry.insert("mod".into(), json!(stamp.now_secs));
        let _ = entry.insert("usn".into(), json!(stamp.usn));
    }
    serde_json::to_string(&Json::Object(object))
        .map_err(|error| invalid(error.to_string()))
}

/// True when the collection keeps its note types in schema-18 tables.
pub fn models_in_tables(
    conn: &Connection,
    col: &records::ColData,
) -> Result<bool, StoreError> {
    if !records::table_exists(conn, "notetypes")? {
        return Ok(false);
    }
    Ok(col.ver >= 18)
}

/// Writes one note type into the schema-18 normalized tables.
pub fn insert_model_tables(
    conn: &Connection,
    model: &NoteModel,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO notetypes (id, name, mtime_secs, usn, config) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            model.id,
            model.name,
            stamp.now_secs,
            stamp.usn,
            records::notetype_config_for(model),
        ],
    )
    .map_err(backend)?;
    insert_model_children(conn, model, stamp)
}

/// Replaces a note type's row and every field and template row of it.
///
/// Field and template ordinals are the row positions, so the rows are removed
/// and written again rather than matched.
pub fn update_model_tables(
    conn: &Connection,
    model: &NoteModel,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE notetypes SET name = ?2, mtime_secs = ?3, usn = ?4, config = ?5 \
         WHERE id = ?1",
        params![
            model.id,
            model.name,
            stamp.now_secs,
            stamp.usn,
            records::notetype_config_for(model),
        ],
    )
    .map_err(backend)?;
    delete_model_children(conn, model.id)?;
    insert_model_children(conn, model, stamp)
}

/// Deletes a note type with its field and template rows.
pub fn delete_model_tables(
    conn: &Connection,
    id: Id,
) -> Result<(), StoreError> {
    delete_model_children(conn, id)?;
    conn.execute("DELETE FROM notetypes WHERE id = ?1", params![id])
        .map_err(backend)?;
    Ok(())
}

fn delete_model_children(conn: &Connection, id: Id) -> Result<(), StoreError> {
    conn.execute("DELETE FROM fields WHERE ntid = ?1", params![id])
        .map_err(backend)?;
    conn.execute("DELETE FROM templates WHERE ntid = ?1", params![id])
        .map_err(backend)?;
    Ok(())
}

fn insert_model_children(
    conn: &Connection,
    model: &NoteModel,
    stamp: &ColStamp,
) -> Result<(), StoreError> {
    for (index, name) in model.fields.iter().enumerate() {
        let ord = i64::try_from(index).unwrap_or_default();
        let tag = model.field_tags.get(index).copied().flatten();
        conn.execute(
            "INSERT INTO fields (ntid, ord, name, config) VALUES (?1, ?2, ?3, ?4)",
            params![model.id, ord, name, records::field_config_for(model, index, tag)],
        )
        .map_err(backend)?;
    }
    let stamped = column_exists(conn, "templates", "mtime_secs")?;
    for (position, template) in model.templates.iter().enumerate() {
        let ord = i64::from(template.ord);
        let config = records::template_config_for(
            model,
            position,
            &template.question_format,
            &template.answer_format,
        );
        if stamped {
            conn.execute(
                "INSERT INTO templates (ntid, ord, name, mtime_secs, usn, config) VALUES (?1, \
                 ?2, ?3, ?4, ?5, ?6)",
                params![
                    model.id,
                    ord,
                    template.name,
                    stamp.now_secs,
                    stamp.usn,
                    config
                ],
            )
            .map_err(backend)?;
        } else {
            conn.execute(
                "INSERT INTO templates (ntid, ord, name, config) VALUES (?1, ?2, ?3, ?4)",
                params![model.id, ord, template.name, config],
            )
            .map_err(backend)?;
        }
    }
    Ok(())
}

/// Removes one model from `col.models` JSON and returns the new document.
pub fn models_json_without(json: &str, id: Id) -> Result<String, StoreError> {
    let mut object: Map<String, Json> =
        serde_json::from_str(json).unwrap_or_default();
    let _ = object.remove(&id.to_string());
    serde_json::to_string(&Json::Object(object))
        .map_err(|error| invalid(error.to_string()))
}

/// Writes a note type into normalized tables with explicit import stamps.
///
/// # Errors
///
/// Returns an error when a normalized row cannot be written.
#[expect(
    clippy::too_many_arguments,
    reason = "import passes explicit connection, note type, and stamps"
)]
pub fn insert_model_tables_for_import(
    conn: &Connection,
    model: &NoteModel,
    mtime_secs: i64,
    usn: i32,
) -> Result<(), StoreError> {
    let stamp = ColStamp {
        usn,
        modified: mtime_secs,
        scm: mtime_secs,
        now_secs: mtime_secs,
    };
    insert_model_tables(conn, model, &stamp)
}

pub fn placeholders(start: i64, count: usize) -> String {
    (0..count)
        .map(|index| {
            let number =
                start.saturating_add(i64::try_from(index).unwrap_or_default());
            format!("?{number}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
