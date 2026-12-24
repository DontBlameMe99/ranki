use crate::anki;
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

pub struct ColStamp {
    pub usn: i32,
    pub modified: i64,
    pub scm: i64,
    pub now_secs: i64,
}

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
        // A grave id is dead: reusing it would let a later sync deletion land on the live row that took the id.
        let graved: bool = has_graves
            && conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM graves WHERE oid = ?1)",
                    [id],
                    |row| row.get(0),
                )
                .map_err(backend)?;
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
        .prepare_cached("SELECT MAX(id) FROM revlog")
        .map_err(backend)?
        .query_row([], |row| row.get(0))
        .map_err(backend)?;
    Ok(highest.map_or(preferred, |maximum| {
        preferred.max(maximum.saturating_add(1))
    }))
}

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

pub fn models_in_tables(
    conn: &Connection,
    col: &records::ColData,
) -> Result<bool, StoreError> {
    if !records::table_exists(conn, "notetypes")? {
        return Ok(false);
    }
    Ok(col.ver >= 18)
}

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
            records::TemplatePayload::new(
                position,
                &template.question_format,
                &template.answer_format,
            ),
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

pub fn models_json_without(json: &str, id: Id) -> Result<String, StoreError> {
    let mut object: Map<String, Json> =
        serde_json::from_str(json).unwrap_or_default();
    let _ = object.remove(&id.to_string());
    serde_json::to_string(&Json::Object(object))
        .map_err(|error| invalid(error.to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportStamp {
    pub mtime_secs: i64,
    pub usn: i32,
}

impl ImportStamp {
    #[must_use]
    pub const fn new(mtime_secs: i64, usn: i32) -> Self {
        Self { mtime_secs, usn }
    }

    const fn to_col_stamp(self) -> ColStamp {
        ColStamp {
            usn: self.usn,
            modified: self.mtime_secs,
            scm: self.mtime_secs,
            now_secs: self.mtime_secs,
        }
    }
}

pub fn insert_model_tables_for_import(
    conn: &Connection,
    model: &NoteModel,
    stamp: ImportStamp,
) -> Result<(), StoreError> {
    insert_model_tables(conn, model, &stamp.to_col_stamp())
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
