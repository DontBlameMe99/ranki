use std::collections::BTreeMap;

use crate::anki;
use crate::anki::proto_bool;
use crate::anki::proto_i64;
use crate::anki::proto_u32;
use crate::conn::Query;
use ranki_model::Card;
use ranki_model::CardQueue;
use ranki_model::CardTemplate;
use ranki_model::CardType;
use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::Note;
use ranki_model::NoteKind;
use ranki_model::NoteModel;
use ranki_model::RevLog;
use ranki_model::RevLogKind;
use ranki_model::StockModelKind;
use ranki_model::StoreError;
use ranki_model::decode_hex;
use ranki_model::encode_hex;
use ranki_model::stock::STOCK_LATEX_POST;
use ranki_model::stock::STOCK_LATEX_PRE;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Result as SqlResult;
use rusqlite::Row;
use rusqlite::params;
use rusqlite::types::Type;
use rusqlite::types::Value;
use serde_json::Map;
use serde_json::Value as Json;
use serde_json::json;

pub struct ColData {
    pub modified: i64,
    pub scm: i64,
    pub ver: i64,
    pub conf: String,
    pub dconf: String,
    pub models: String,
    pub decks: String,
}

pub fn read_col(conn: &Connection) -> Result<ColData, StoreError> {
    conn.query_row(
        "SELECT mod, scm, ver, conf, dconf, models, decks FROM col WHERE id = 1",
        [],
        |row| {
            Ok(ColData {
                modified: row.get(0)?,
                scm: row.get(1)?,
                ver: row.get(2)?,
                conf: text(row.get(3)?),
                dconf: text(row.get(4)?),
                models: text(row.get(5)?),
                decks: text(row.get(6)?),
            })
        },
    )
    .map_err(crate::backend)
}

pub fn read_col_decks(conn: &Connection) -> Result<String, StoreError> {
    conn.query_row("SELECT decks FROM col WHERE id = 1", [], |row| {
        Ok(text(row.get::<_, Value>(0)?))
    })
    .map_err(crate::backend)
}

pub const CARD_COLUMNS: &str = "id, nid, did, ord, mod, usn, type, queue, due, ivl, \
    factor, reps, lapses, left, odue, odid, flags, data";

pub fn read_col_ver(conn: &Connection) -> Result<i64, StoreError> {
    let mut statement = conn
        .prepare_cached("SELECT ver FROM col WHERE id = 1")
        .map_err(crate::backend)?;
    statement
        .query_row([], |row| row.get(0))
        .map_err(crate::backend)
}

pub struct NewCardRow {
    pub card_id: Id,
    pub note_id: Id,
    pub deck_id: Id,
    pub ordinal: i64,
    pub modified: i64,
    pub usn: i32,
    pub due: i64,
}

impl NewCardRow {
    pub fn insert(&self, conn: &Connection) -> Result<(), StoreError> {
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, \
             factor, reps, lapses, left, odue, odid, flags, data) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0, ?7, 0, 0, 0, 0, 0, 0, 0, 0, ?8)",
            params![
                self.card_id,
                self.note_id,
                self.deck_id,
                self.ordinal,
                self.modified,
                self.usn,
                self.due,
                format!("{{\"pos\":{}}}", self.due),
            ],
        )
        .map(|_| ())
        .map_err(crate::backend)
    }
}

pub struct RevlogRow<'a> {
    pub id: Id,
    pub usn: i32,
    pub log: &'a RevLog,
}

impl<'a> RevlogRow<'a> {
    #[must_use]
    pub const fn new(id: Id, usn: i32, log: &'a RevLog) -> Self {
        Self { id, usn, log }
    }

    pub fn insert(&self, conn: &Connection) -> Result<(), StoreError> {
        let mut insert = conn
            .prepare_cached(
                "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, \
                 type) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(crate::backend)?;
        insert
            .execute(params![
                self.id,
                self.log.card_id,
                self.usn,
                self.log.ease,
                self.log.interval,
                self.log.last_interval,
                self.log.factor,
                self.log.time_ms,
                self.log.kind.code(),
            ])
            .map(|_| ())
            .map_err(crate::backend)
    }
}

pub fn card_from_row(row: &Row<'_>) -> SqlResult<Card> {
    let ordinal = anki::as_u16(row.get(3)?).map_err(conversion)?;
    let factor = anki::as_u32(row.get(10)?).map_err(conversion)?;
    let reps = anki::as_u32(row.get(11)?).map_err(conversion)?;
    let lapses = anki::as_u32(row.get(12)?).map_err(conversion)?;
    let left = anki::as_u32(row.get(13)?).map_err(conversion)?;
    Ok(Card {
        id: row.get(0)?,
        note_id: row.get(1)?,
        deck_id: row.get(2)?,
        ordinal,
        modified: row.get(4)?,
        usn: i32::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
        card_type: CardType::from_code(row.get(6)?),
        queue: CardQueue::from_code(row.get(7)?),
        due: row.get(8)?,
        interval: i32::try_from(row.get::<_, i64>(9)?).unwrap_or(i32::MAX),
        factor,
        reps,
        lapses,
        left,
        original_due: row.get(14)?,
        original_deck_id: row.get(15)?,
        flags: i32::try_from(row.get::<_, i64>(16)?).unwrap_or(0),
        data: text(row.get(17)?),
    })
}

pub fn note_from_row(row: &Row<'_>) -> SqlResult<Note> {
    let fields = text(row.get::<_, Value>(6)?);
    let raw = row.get::<_, i64>(8)?;
    let checksum = u32::try_from(raw & i64::from(u32::MAX)).unwrap_or(0);
    Ok(Note {
        id: row.get(0)?,
        guid: text(row.get(1)?),
        model_id: row.get(2)?,
        modified: row.get(3)?,
        usn: i32::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
        tags: anki::decode_tags(&text(row.get::<_, Value>(5)?)),
        fields: anki::decode_fields(&fields),
        sort_field: text(row.get::<_, Value>(7)?),
        checksum: anki::signed_i32(checksum),
        flags: i32::try_from(row.get::<_, i64>(9)?).unwrap_or(0),
        data: text(row.get(10)?),
    })
}

pub fn revlog_from_row(row: &Row<'_>) -> SqlResult<RevLog> {
    let ease = u8::try_from(row.get::<_, i64>(3)?).unwrap_or(0);
    let kind = u8::try_from(row.get::<_, i64>(8)?).unwrap_or(0);
    Ok(RevLog {
        id: row.get(0)?,
        card_id: row.get(1)?,
        usn: i32::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
        ease,
        interval: i32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
        last_interval: i32::try_from(row.get::<_, i64>(5)?).unwrap_or_default(),
        factor: anki::as_u32(row.get(6)?).map_err(conversion)?,
        time_ms: anki::as_u32(row.get(7)?).map_err(conversion)?,
        kind: RevLogKind::from_code(kind),
    })
}

pub fn decks_from_json(json: &str) -> Result<Vec<Deck>, StoreError> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let value: Json = serde_json::from_str(json)
        .map_err(|error| crate::invalid(error.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| crate::invalid("decks is not an object"))?;
    let mut decks = Vec::with_capacity(object.len());
    for (key, value) in object {
        let id = canonical_id(key, "deck id")?;
        decks.push(Deck {
            id,
            name: value
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .into(),
            description: value
                .get("desc")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .into(),
        });
    }
    decks.sort_unstable_by_key(|deck| deck.id);
    Ok(decks)
}

fn ordinal_at(entry: (usize, &Json)) -> u16 {
    template_ordinal(entry.1, entry.0)
}

fn template_ordinal(template: &Json, position: usize) -> u16 {
    template
        .get("ord")
        .and_then(Json::as_u64)
        .and_then(|ord| u16::try_from(ord).ok())
        .unwrap_or_else(|| u16::try_from(position).unwrap_or_default())
}

pub fn models_from_json(json: &str) -> Result<Vec<NoteModel>, StoreError> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let value: Json = serde_json::from_str(json)
        .map_err(|error| crate::invalid(error.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| crate::invalid("models is not an object"))?;
    let mut models = Vec::with_capacity(object.len());
    for (key, value) in object {
        models.push(model_from_json(key, value)?);
    }
    models.sort_unstable_by_key(|model| model.id);
    Ok(models)
}

pub fn canonical_id(key: &str, what: &str) -> Result<Id, StoreError> {
    let id = key
        .parse::<Id>()
        .map_err(|_| crate::invalid(format!("invalid {what}")))?;
    if key == id.to_string() {
        Ok(id)
    } else {
        Err(crate::invalid(format!("invalid {what}")))
    }
}
fn model_from_json(key: &str, value: &Json) -> Result<NoteModel, StoreError> {
    let id = canonical_id(key, "model id")?;
    let templates = value.get("tmpls").and_then(Json::as_array);
    let kind = NoteKind::from_code(
        value
            .get("type")
            .and_then(Json::as_i64)
            .and_then(|code| i32::try_from(code).ok())
            .unwrap_or_default(),
    );
    let fields = string_array(value.get("flds"), "name");
    let field_tags = field_tags_of(value.get("flds"));
    let template_ordinals = templates.map_or_else(Vec::new, |items| {
        items.iter().enumerate().map(ordinal_at).collect()
    });
    let raw_config = value
        .get("_rankiRawConfig")
        .and_then(Json::as_str)
        .and_then(decode_hex);
    let model = NoteModel {
        id,
        name: value
            .get("name")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .into(),
        fields,
        templates: templates.map_or_else(Vec::new, |items| {
            items
                .iter()
                .enumerate()
                .map(|(position, template)| CardTemplate {
                    name: template
                        .get("name")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .into(),
                    question_format: template
                        .get("qfmt")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .into(),
                    answer_format: template
                        .get("afmt")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .into(),
                    ord: template_ordinal(template, position),
                })
                .collect()
        }),
        css: value
            .get("css")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .into(),
        sort_field_index: value
            .get("sortf")
            .and_then(Json::as_u64)
            .and_then(|index| u16::try_from(index).ok())
            .unwrap_or_default(),
        kind,
        original_stock_kind: value
            .get("originalStockKind")
            .and_then(Json::as_i64)
            .and_then(|kind| i32::try_from(kind).ok()),
        field_tags,
        template_ordinals,
        raw_config,
        raw_json: serde_json::to_string(value).ok(),
    };
    Ok(model)
}

pub fn decks_from_tables(conn: &Connection) -> Result<Vec<Deck>, StoreError> {
    let mut decks = Query::new("SELECT id, name, common FROM decks", [])
        .fetch_all(conn, |row| {
            let blob: Value = row.get(2)?;
            let description = match blob {
                Value::Blob(bytes) => {
                    anki::protobuf_string(&bytes, 4).unwrap_or_default()
                }
                Value::Null
                | Value::Integer(_)
                | Value::Real(_)
                | Value::Text(_) => String::new(),
            };
            Ok(Deck {
                id: row.get(0)?,
                name: anki::decode_deck_name(&text(row.get::<_, Value>(1)?)),
                description,
            })
        })?;
    decks.sort_unstable_by_key(|deck| deck.id);
    Ok(decks)
}

fn config_blob(value: &Value) -> Vec<u8> {
    match value {
        Value::Blob(bytes) => bytes.clone(),
        Value::Null | Value::Integer(_) | Value::Real(_) | Value::Text(_) => {
            Vec::new()
        }
    }
}

fn other_hex(bytes: &[u8]) -> String {
    encode_hex(&anki::protobuf_bytes(bytes, 255).unwrap_or_default())
}

fn unknown_hex(bytes: &[u8], known: &[u32]) -> String {
    encode_hex(&anki::protobuf_unknown_fields(bytes, known))
}

fn field_json(ord: usize, name: &str, config: &[u8]) -> Json {
    json!({
        "name": name,
        "ord": ord,
        "sticky": proto_bool(config, 1),
        "rtl": proto_bool(config, 2),
        "font": anki::protobuf_string(config, 3).unwrap_or_else(|| "Arial".into()),
        "size": proto_u32(config, 4).unwrap_or(20),
        "description": anki::protobuf_string(config, 5).unwrap_or_default(),
        "plainText": proto_bool(config, 6),
        "collapsed": proto_bool(config, 7),
        "excludeFromSearch": proto_bool(config, 8),
        "id": proto_i64(config, 9),
        "tag": proto_u32(config, 10),
        "preventDeletion": proto_bool(config, 11),
        "_rankiOther": other_hex(config),
        "_rankiUnknown": unknown_hex(config, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    })
}

struct TemplateJson<'a> {
    ord: u16,
    name: &'a str,
    mtime_secs: i64,
    usn: i32,
    config: &'a [u8],
}

impl TemplateJson<'_> {
    fn build(&self) -> Json {
        let config = self.config;
        json!({
            "name": self.name,
            "ord": self.ord,
            "qfmt": anki::protobuf_string(config, 1).unwrap_or_default(),
            "afmt": anki::protobuf_string(config, 2).unwrap_or_default(),
            "bqfmt": anki::protobuf_string(config, 3).unwrap_or_default(),
            "bafmt": anki::protobuf_string(config, 4).unwrap_or_default(),
            "did": proto_i64(config, 5),
            "bfont": anki::protobuf_string(config, 6).unwrap_or_default(),
            "bsize": proto_u32(config, 7).unwrap_or_default(),
            "id": proto_i64(config, 8),
            "mod": self.mtime_secs,
            "usn": self.usn,
            "_rankiOther": other_hex(config),
            "_rankiUnknown": unknown_hex(config, &[1, 2, 3, 4, 5, 6, 7, 8]),
        })
    }
}

fn reqs_json(config: &[u8]) -> Json {
    let kinds = ["none", "any", "all"];
    let reqs = anki::protobuf_messages(config, 8)
        .iter()
        .map(|message| {
            let kind =
                usize::try_from(proto_u32(message, 2).unwrap_or_default())
                    .unwrap_or_default();
            let fields = anki::protobuf_varints(message, 3)
                .into_iter()
                .filter_map(|value| u32::try_from(value).ok())
                .collect::<Vec<_>>();
            json!([
                proto_u32(message, 1).unwrap_or_default(),
                kinds.get(kind).copied().unwrap_or("none"),
                fields
            ])
        })
        .collect::<Vec<_>>();
    Json::Array(reqs)
}
struct ModelJson<'a> {
    id: Id,
    name: &'a str,
    mtime_secs: i64,
    usn: i32,
    config: &'a [u8],
}

impl ModelJson<'_> {
    fn build(&self) -> Json {
        let config = self.config;
        json!({
            "id": self.id,
            "name": self.name,
            "type": proto_u32(config, 1).unwrap_or_default(),
            "mod": self.mtime_secs,
            "usn": self.usn,
            "sortf": proto_u32(config, 2).unwrap_or_default(),
            "did": proto_i64(config, 4).unwrap_or(1),
            "css": anki::protobuf_string(config, 3).unwrap_or_default(),
            "latexPre": anki::protobuf_string(config, 5).unwrap_or_default(),
            "latexPost": anki::protobuf_string(config, 6).unwrap_or_default(),
            "latexSvg": proto_bool(config, 7),
            "req": reqs_json(config),
            "flds": [],
            "tmpls": [],
            "originalStockKind": proto_u32(config, 9),
            "originalId": proto_i64(config, 10),
            "_rankiRawConfig": other_hex(config),
            "_rankiUnknown": unknown_hex(config, &[1, 2, 3, 5, 6, 7, 8, 9, 10]),
        })
    }
}

pub fn models_from_tables(
    conn: &Connection,
) -> Result<Vec<NoteModel>, StoreError> {
    models_from_tables_with_prefix(conn, "main")
}

pub fn models_from_tables_with_prefix(
    conn: &Connection,
    prefix: &str,
) -> Result<Vec<NoteModel>, StoreError> {
    if !matches!(prefix, "main" | "incoming") {
        return Err(crate::invalid("invalid table prefix"));
    }
    let mut tables = ModelTables::default();
    load_models(conn, prefix, &mut tables)?;
    add_fields(conn, prefix, &mut tables)?;
    add_templates(conn, prefix, &mut tables)?;
    Ok(tables.finish())
}

#[derive(Default)]
struct ModelTables {
    models: BTreeMap<Id, NoteModel>,
    raw_json: BTreeMap<Id, Json>,
}

impl ModelTables {
    fn finish(mut self) -> Vec<NoteModel> {
        for (id, model) in &mut self.models {
            model.raw_json = self
                .raw_json
                .get(id)
                .and_then(|entry| serde_json::to_string(entry).ok());
            infer_cloze_tags(model);
        }
        self.models.into_values().collect()
    }
}

fn load_models(
    conn: &Connection,
    prefix: &str,
    tables: &mut ModelTables,
) -> Result<(), StoreError> {
    let sql = format!(
        "SELECT id, name, mtime_secs, usn, config FROM {prefix}.notetypes"
    );
    let mut statement = conn.prepare(&sql).map_err(crate::backend)?;
    let rows = statement
        .query_map([], |row| {
            let id = row.get::<_, i64>(0)?;
            let name = text(row.get::<_, Value>(1)?);
            let mtime_secs = row.get::<_, i64>(2)?;
            let usn = i32::try_from(row.get::<_, i64>(3)?).unwrap_or_default();
            let config = config_blob(&row.get::<_, Value>(4)?);
            let kind = proto_u32(&config, 1).unwrap_or_default();
            let sort = proto_u32(&config, 2).unwrap_or_default();
            let stock = proto_u32(&config, 9);
            let css = anki::protobuf_string(&config, 3).unwrap_or_default();
            let other = anki::protobuf_bytes(&config, 255).unwrap_or_default();
            let entry = ModelJson {
                id,
                name: &name,
                mtime_secs,
                usn,
                config: &config,
            }
            .build();
            Ok((
                id,
                NoteModel {
                    id,
                    name,
                    fields: Vec::new(),
                    templates: Vec::new(),
                    css,
                    sort_field_index: u16::try_from(sort).unwrap_or_default(),
                    kind: NoteKind::from_code(
                        i32::try_from(kind).unwrap_or_default(),
                    ),
                    original_stock_kind: stock
                        .and_then(|kind| i32::try_from(kind).ok()),
                    field_tags: Vec::new(),
                    template_ordinals: Vec::new(),
                    raw_config: Some(other),
                    raw_json: None,
                },
                entry,
            ))
        })
        .map_err(crate::backend)?;
    for row in rows {
        let (id, model, entry) = row.map_err(crate::backend)?;
        let _ = tables.models.insert(id, model);
        let _ = tables.raw_json.insert(id, entry);
    }
    Ok(())
}

struct FieldRow {
    id: Id,
    ord: usize,
    name: String,
    tag: Option<u32>,
    config: Vec<u8>,
}

impl FieldRow {
    fn apply(self, tables: &mut ModelTables) {
        if let Some(model) = tables.models.get_mut(&self.id) {
            model.fields.push(self.name.clone());
            model.field_tags.push(self.tag);
        }
        if let Some(entry) = tables
            .raw_json
            .get_mut(&self.id)
            .and_then(Json::as_object_mut)
            && let Some(fields) =
                entry.get_mut("flds").and_then(Json::as_array_mut)
        {
            fields.push(field_json(self.ord, &self.name, &self.config));
        }
    }
}

fn add_fields(
    conn: &Connection,
    prefix: &str,
    tables: &mut ModelTables,
) -> Result<(), StoreError> {
    let sql = format!(
        "SELECT ntid, ord, name, config FROM {prefix}.fields ORDER BY ntid, ord"
    );
    let mut statement = conn.prepare(&sql).map_err(crate::backend)?;
    let rows = statement
        .query_map([], |row| {
            let config = config_blob(&row.get::<_, Value>(3)?);
            Ok(FieldRow {
                id: row.get::<_, i64>(0)?,
                ord: usize::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
                name: text(row.get::<_, Value>(2)?),
                tag: proto_u32(&config, 10),
                config,
            })
        })
        .map_err(crate::backend)?;
    for row in rows {
        row.map_err(crate::backend)?.apply(tables);
    }
    Ok(())
}

struct TemplateRow {
    id: Id,
    ord: u16,
    name: String,
    mtime_secs: i64,
    usn: i32,
    config: Vec<u8>,
    question: String,
    answer: String,
}

impl TemplateRow {
    fn apply(self, tables: &mut ModelTables) {
        if let Some(model) = tables.models.get_mut(&self.id) {
            model.templates.push(CardTemplate {
                name: self.name.clone(),
                question_format: self.question,
                answer_format: self.answer,
                ord: self.ord,
            });
            model.template_ordinals.push(self.ord);
        }
        if let Some(entry) = tables
            .raw_json
            .get_mut(&self.id)
            .and_then(Json::as_object_mut)
            && let Some(templates) =
                entry.get_mut("tmpls").and_then(Json::as_array_mut)
        {
            templates.push(
                TemplateJson {
                    ord: self.ord,
                    name: &self.name,
                    mtime_secs: self.mtime_secs,
                    usn: self.usn,
                    config: &self.config,
                }
                .build(),
            );
        }
    }
}

fn add_templates(
    conn: &Connection,
    prefix: &str,
    tables: &mut ModelTables,
) -> Result<(), StoreError> {
    let sql = format!(
        "SELECT ntid, ord, name, mtime_secs, usn, config FROM {prefix}.templates ORDER BY ntid, ord"
    );
    let mut statement = conn.prepare(&sql).map_err(crate::backend)?;
    let rows = statement
        .query_map([], |row| {
            let config = config_blob(&row.get::<_, Value>(5)?);
            let question =
                anki::protobuf_string(&config, 1).unwrap_or_default();
            let answer = anki::protobuf_string(&config, 2).unwrap_or_default();
            Ok(TemplateRow {
                id: row.get::<_, i64>(0)?,
                ord: u16::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
                name: text(row.get::<_, Value>(2)?),
                mtime_secs: row.get::<_, i64>(3)?,
                usn: i32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
                config,
                question,
                answer,
            })
        })
        .map_err(crate::backend)?;
    for row in rows {
        row.map_err(crate::backend)?.apply(tables);
    }
    Ok(())
}

fn parsed_raw_entry(model: &NoteModel) -> Option<Json> {
    model
        .raw_json
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
}

fn json_bool(entry: &Json, key: &str) -> bool {
    entry.get(key).and_then(Json::as_bool).unwrap_or_default()
}

fn json_u64(entry: &Json, key: &str) -> Option<u64> {
    entry.get(key).and_then(Json::as_u64)
}

fn json_string(entry: &Json, key: &str) -> Option<String> {
    entry.get(key).and_then(Json::as_str).map(ToOwned::to_owned)
}

fn put_string(bytes: &mut Vec<u8>, field: u32, value: Option<String>) {
    if let Some(text) = value {
        anki::put_bytes(bytes, field, text.as_bytes());
    }
}

fn put_other(bytes: &mut Vec<u8>, entry: &Json, key: &str) {
    let raw = entry
        .get(key)
        .and_then(Json::as_str)
        .and_then(decode_hex)
        .unwrap_or_default();
    if !raw.is_empty() {
        anki::put_bytes(bytes, 255, &raw);
    }
}

fn put_unknown(bytes: &mut Vec<u8>, entry: &Json, key: &str) {
    let raw = entry
        .get(key)
        .and_then(Json::as_str)
        .and_then(decode_hex)
        .unwrap_or_default();
    bytes.extend_from_slice(&raw);
}

fn put_reqs(bytes: &mut Vec<u8>, model: &NoteModel) {
    let Some(reqs) = parsed_raw_entry(model)
        .and_then(|entry| entry.get("req").and_then(Json::as_array).cloned())
    else {
        return;
    };
    for req in reqs {
        let Some(parts) = req.as_array() else {
            continue;
        };
        let card_ord = parts.first().and_then(Json::as_u64).unwrap_or_default();
        let kind = match parts.get(1).and_then(Json::as_str) {
            Some("any") => 1,
            Some("all") => 2,
            _ => 0,
        };
        let mut message = Vec::new();
        anki::put_varint(&mut message, 1, card_ord);
        anki::put_varint(&mut message, 2, kind);
        let mut field_ords = Vec::new();
        if let Some(ords) = parts.get(2).and_then(Json::as_array) {
            append_req_ords(&mut field_ords, ords);
        }
        if !field_ords.is_empty() {
            anki::put_bytes(&mut message, 3, &field_ords);
        }
        anki::put_bytes(bytes, 8, &message);
    }
}

fn append_req_ords(fields: &mut Vec<u8>, ords: &[Json]) {
    for ord in ords.iter().filter_map(Json::as_u64) {
        anki::append_varint(fields, ord);
    }
}

fn stock_latex(model: &NoteModel) -> Option<(&'static str, &'static str)> {
    StockModelKind::of(model).map(|_| (STOCK_LATEX_PRE, STOCK_LATEX_POST))
}

fn filled_latex(
    entry: &Json,
    key: &str,
    fallback: Option<&str>,
) -> Option<String> {
    json_string(entry, key).map_or_else(|| fallback.map(str::to_owned), Some)
}
// Anki drops _ranki* keys when it rewrites schema 11 JSON, so Ranki preserves them on its side of that layout.
pub fn notetype_config_for(model: &NoteModel) -> Vec<u8> {
    let mut bytes = Vec::new();
    anki::put_varint(
        &mut bytes,
        1,
        u64::try_from(model.kind.code()).unwrap_or(0),
    );
    anki::put_varint(&mut bytes, 2, u64::from(model.sort_field_index));
    anki::put_bytes(&mut bytes, 3, model.css.as_bytes());
    if let Some(entry) = parsed_raw_entry(model) {
        let stock = stock_latex(model);
        put_string(
            &mut bytes,
            5,
            filled_latex(&entry, "latexPre", stock.map(|value| value.0)),
        );
        put_string(
            &mut bytes,
            6,
            filled_latex(&entry, "latexPost", stock.map(|value| value.1)),
        );
        if json_bool(&entry, "latexSvg") || json_bool(&entry, "latexsvg") {
            anki::put_varint(&mut bytes, 7, 1);
        }
        if let Some(stock) = model.original_stock_kind {
            anki::put_varint(&mut bytes, 9, u64::try_from(stock).unwrap_or(0));
        }
        put_unknown(&mut bytes, &entry, "_rankiUnknown");
        if let Some(original) = json_u64(&entry, "originalId") {
            anki::put_varint(&mut bytes, 10, original);
        }
    } else {
        if let Some((pre, post)) = stock_latex(model) {
            put_string(&mut bytes, 5, Some(pre.to_owned()));
            put_string(&mut bytes, 6, Some(post.to_owned()));
        }
        if let Some(stock) = model.original_stock_kind {
            anki::put_varint(&mut bytes, 9, u64::try_from(stock).unwrap_or(0));
        }
    }
    if let Some(raw) = &model.raw_config
        && !raw.is_empty()
    {
        anki::put_bytes(&mut bytes, 255, raw);
    }
    put_reqs(&mut bytes, model);
    bytes
}

pub fn field_config_for(
    model: &NoteModel,
    ord: usize,
    tag: Option<u32>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(entry) = parsed_raw_entry(model)
        .as_ref()
        .and_then(|entry| entry.get("flds"))
        .and_then(Json::as_array)
        .and_then(|fields| fields.get(ord))
    {
        if json_bool(entry, "sticky") {
            anki::put_varint(&mut bytes, 1, 1);
        }
        if json_bool(entry, "rtl") {
            anki::put_varint(&mut bytes, 2, 1);
        }
        put_string(&mut bytes, 3, json_string(entry, "font"));
        if let Some(size) = json_u64(entry, "size") {
            anki::put_varint(&mut bytes, 4, size);
        }
        put_string(&mut bytes, 5, json_string(entry, "description"));
        write_field_flags(&mut bytes, entry);
        if let Some(id) = json_u64(entry, "id") {
            anki::put_varint(&mut bytes, 9, id);
        }
        put_other(&mut bytes, entry, "_rankiOther");
        put_unknown(&mut bytes, entry, "_rankiUnknown");
    }
    let fallback_tag = parsed_raw_entry(model)
        .as_ref()
        .and_then(|entry| entry.get("flds"))
        .and_then(Json::as_array)
        .and_then(|fields| fields.get(ord))
        .and_then(|entry| entry.get("tag"))
        .and_then(Json::as_u64)
        .and_then(|value| u32::try_from(value).ok());
    if let Some(resolved) = tag.or(fallback_tag) {
        anki::put_varint(&mut bytes, 10, u64::from(resolved));
    }
    bytes
}

#[derive(Clone, Copy)]
pub struct TemplatePayload<'a> {
    pub position: usize,
    pub question: &'a str,
    pub answer: &'a str,
}

impl<'a> TemplatePayload<'a> {
    #[must_use]
    pub const fn new(
        position: usize,
        question: &'a str,
        answer: &'a str,
    ) -> Self {
        Self {
            position,
            question,
            answer,
        }
    }
}

pub fn template_config_for(
    model: &NoteModel,
    payload: TemplatePayload<'_>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    anki::put_bytes(&mut bytes, 1, payload.question.as_bytes());
    anki::put_bytes(&mut bytes, 2, payload.answer.as_bytes());
    if let Some(entry) = parsed_raw_entry(model)
        .as_ref()
        .and_then(|entry| entry.get("tmpls"))
        .and_then(Json::as_array)
        .and_then(|templates| templates.get(payload.position))
    {
        put_string(&mut bytes, 3, json_string(entry, "bqfmt"));
        put_string(&mut bytes, 4, json_string(entry, "bafmt"));
        if let Some(did) = json_u64(entry, "did") {
            anki::put_varint(&mut bytes, 5, did);
        }
        put_string(&mut bytes, 6, json_string(entry, "bfont"));
        if let Some(size) = json_u64(entry, "bsize") {
            anki::put_varint(&mut bytes, 7, size);
        }
        if let Some(id) = json_u64(entry, "id") {
            anki::put_varint(&mut bytes, 8, id);
        }
        put_other(&mut bytes, entry, "_rankiOther");
        put_unknown(&mut bytes, entry, "_rankiUnknown");
    }
    bytes
}

fn write_field_flags(bytes: &mut Vec<u8>, entry: &Json) {
    for (field, key) in [
        (6, "plainText"),
        (7, "collapsed"),
        (8, "excludeFromSearch"),
        (11, "preventDeletion"),
    ] {
        if json_bool(entry, key) {
            anki::put_varint(bytes, field, 1);
        }
    }
}

#[must_use]
pub fn models_to_json(models: &[NoteModel]) -> Json {
    let mut map = Map::new();
    for model in models {
        let mut entry =
            parsed_raw_entry(model).unwrap_or_else(|| model_entry(model));
        overlay_model(&mut entry, model);
        let _ = map.insert(model.id.to_string(), entry);
    }
    Json::Object(map)
}

fn model_entry(model: &NoteModel) -> Json {
    let fields = model
        .fields
        .iter()
        .enumerate()
        .map(|(ord, name)| {
            let tag = model.field_tags.get(ord).copied().flatten();
            default_field_json(name, ord, tag)
        })
        .collect::<Vec<_>>();
    let templates = model
        .templates
        .iter()
        .map(|template| {
            json!({
                "name": template.name,
                "ord": template.ord,
                "qfmt": template.question_format,
                "afmt": template.answer_format,
                "bqfmt": "",
                "bafmt": "",
                "did": null,
                "bfont": "",
                "bsize": 0,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "id": model.id,
        "name": model.name,
        "type": model.kind.code(),
        "mod": 0,
        "usn": 0,
        "sortf": model.sort_field_index,
        "did": 1,
        "flds": fields,
        "tmpls": templates,
        "css": model.css,
        "latexPre": stock_latex(model).map_or("", |(pre, _post)| pre),
        "latexPost": stock_latex(model).map_or("\\end{document}", |(_pre, post)| post),
        "latexsvg": false,
        "req": [],
    })
}

fn default_field_json(name: &str, ord: usize, tag: Option<u32>) -> Json {
    json!({
        "name": name,
        "ord": ord,
        "sticky": false,
        "rtl": false,
        "font": "Arial",
        "size": 20,
        "tag": tag,
    })
}

fn overlay_model(entry: &mut Json, model: &NoteModel) {
    overlay_model_meta(entry, model);
    overlay_model_fields(entry, model);
    overlay_model_templates(entry, model);
}

fn overlay_model_meta(entry: &mut Json, model: &NoteModel) {
    let Some(object) = entry.as_object_mut() else {
        return;
    };
    let _ = object.insert("id".into(), json!(model.id));
    let _ = object.insert("name".into(), json!(model.name));
    let _ = object.insert("type".into(), json!(model.kind.code()));
    let _ = object.insert("sortf".into(), json!(model.sort_field_index));
    let _ = object.insert("css".into(), json!(model.css));
    let _ = object.entry("mod").or_insert(json!(0));
    let _ = object.entry("usn").or_insert(json!(0));
    fill_latex_defaults(object, stock_latex(model));
    let _ = object.entry("req").or_insert(json!([]));
    if let Some(kind) = model.original_stock_kind {
        let _ = object.insert("originalStockKind".into(), json!(kind));
    }
    if let Some(raw) = &model.raw_config {
        let _ = object.insert("_rankiRawConfig".into(), json!(encode_hex(raw)));
    }
}

fn fill_latex_defaults(
    object: &mut Map<String, Json>,
    stock: Option<(&str, &str)>,
) {
    for (key, fallback) in [
        ("latexPre", stock.map_or("", |(pre, _post)| pre)),
        ("latexPost", stock.map_or("", |(_pre, post)| post)),
    ] {
        if object.get(key).is_none_or(Json::is_null) {
            let _ = object.insert(key.into(), json!(fallback));
        }
    }
}

fn overlay_model_fields(entry: &mut Json, model: &NoteModel) {
    let Some(object) = entry.as_object_mut() else {
        return;
    };
    let value = object.entry("flds").or_insert_with(|| json!([]));
    let Some(fields) = value.as_array_mut() else {
        return;
    };
    fields.truncate(model.fields.len());
    for ord in 0..model.fields.len() {
        overlay_field_entry(fields, ord, model);
    }
}

fn overlay_field_entry(fields: &mut Vec<Json>, ord: usize, model: &NoteModel) {
    let name = model.fields.get(ord).map_or("", String::as_str);
    let tag = model.field_tags.get(ord).copied().flatten();
    if fields.len() <= ord {
        fields.push(default_field_json(name, ord, tag));
        return;
    }
    if let Some(field) = fields.get_mut(ord).and_then(Json::as_object_mut) {
        let _ = field.insert("name".into(), json!(name));
        let _ = field.insert("ord".into(), json!(ord));
        let _ = field.insert("tag".into(), json!(tag));
    }
}

fn overlay_model_templates(entry: &mut Json, model: &NoteModel) {
    let Some(object) = entry.as_object_mut() else {
        return;
    };
    let value = object.entry("tmpls").or_insert_with(|| json!([]));
    let Some(templates) = value.as_array_mut() else {
        return;
    };
    templates.truncate(model.templates.len());
    for (position, template) in model.templates.iter().enumerate() {
        overlay_template_entry(templates, position, template);
    }
}

fn overlay_template_entry(
    templates: &mut Vec<Json>,
    position: usize,
    template: &CardTemplate,
) {
    let mut value = json!({
        "name": template.name,
        "ord": template.ord,
        "qfmt": template.question_format,
        "afmt": template.answer_format,
    });
    if templates.len() <= position {
        if let Some(object) = value.as_object_mut() {
            let _ = object.insert("bqfmt".into(), json!(""));
            let _ = object.insert("bafmt".into(), json!(""));
            let _ = object.insert("did".into(), Json::Null);
        }
        templates.push(value);
        return;
    }
    if let Some(object) =
        templates.get_mut(position).and_then(Json::as_object_mut)
        && let Some(source) = value.as_object()
    {
        for (key, field) in source {
            let _ = object.insert(key.clone(), field.clone());
        }
    }
}

pub fn table_exists(conn: &Connection, name: &str) -> Result<bool, StoreError> {
    let mut statement = conn
        .prepare_cached(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        )
        .map_err(crate::backend)?;
    statement
        .query_row([name], |_| Ok(()))
        .optional()
        .map(|value| value.is_some())
        .map_err(crate::backend)
}

fn conversion(error: StoreError) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(error))
}

fn string_array(value: Option<&Json>, key: &str) -> Vec<String> {
    let Some(items) = value.and_then(Json::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.get(key).and_then(Json::as_str))
        .map(ToOwned::to_owned)
        .collect()
}
fn field_tags_of(value: Option<&Json>) -> Vec<Option<u32>> {
    let Some(items) = value.and_then(Json::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| {
            item.get("tag")
                .and_then(Json::as_u64)
                .and_then(|tag| u32::try_from(tag).ok())
        })
        .collect()
}

fn infer_cloze_tags(model: &mut NoteModel) {
    if !model.is_cloze()
        || model.field_tags.iter().any(Option::is_some)
        || model.templates.is_empty()
    {
        return;
    }
    let Some(question) =
        model.templates.first().map(|item| &item.question_format)
    else {
        return;
    };
    let Some(start) = question.find("{{cloze:") else {
        return;
    };
    let name_start = start.saturating_add(8);
    let Some(name) = question
        .get(name_start..)
        .and_then(|tail| tail.find("}}").and_then(|end| tail.get(..end)))
    else {
        return;
    };
    let Some(index) = model.fields.iter().position(|field| field == name)
    else {
        return;
    };
    if let Some(tag) = model.field_tags.get_mut(index) {
        *tag = Some(0);
    }
    if let Some(tag) =
        model
            .field_tags
            .iter_mut()
            .enumerate()
            .find_map(|(position, tag)| {
                (position != index && tag.is_none()).then_some(tag)
            })
    {
        *tag = Some(1);
    }
}

#[must_use]
pub fn text(raw: Value) -> String {
    match raw {
        Value::Text(value) => value,
        Value::Blob(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Value::Integer(number) => number.to_string(),
        Value::Real(number) => number.to_string(),
        Value::Null => String::new(),
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::anki;

    fn chunk(field: u32, value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        anki::put_varint(&mut bytes, field, value);
        bytes
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[test]
    fn notetype_field_and_template_unknown_fields_survive_rewrite() {
        let notetype_unknown = chunk(99, 42);
        let field_unknown = chunk(12, 7);
        let template_unknown = chunk(9, 3);
        let hex = |bytes: &[u8]| encode_hex(bytes);
        let json = format!(
            r#"{{"77": {{"id": 77, "name": "N", "type": 0, "sortf": 0, "css": "",
                "_rankiRawConfig": "{}", "_rankiUnknown": "{}",
                "flds": [{{"name": "Front", "ord": 0, "_rankiOther": "{}", "_rankiUnknown": "{}"}}],
                "tmpls": [{{"name": "Card 1", "ord": 0, "qfmt": "q", "afmt": "a",
                    "_rankiOther": "{}", "_rankiUnknown": "{}"}}]}}}}"#,
            hex(b"other"),
            hex(&notetype_unknown),
            hex(b"field-other"),
            hex(&field_unknown),
            hex(b"template-other"),
            hex(&template_unknown),
        );
        let models = models_from_json(&json).expect("models");
        let model = &models[0];
        assert!(contains(&notetype_config_for(model), &notetype_unknown));
        assert!(contains(&notetype_config_for(model), b"other"));
        assert!(contains(&field_config_for(model, 0, None), &field_unknown));
        assert!(contains(&field_config_for(model, 0, None), b"field-other"));
        assert!(contains(
            &template_config_for(model, TemplatePayload::new(0, "q", "a"),),
            &template_unknown
        ));
        assert!(contains(
            &template_config_for(model, TemplatePayload::new(0, "q", "a"),),
            b"template-other"
        ));
        let model = NoteModel {
            id: 77,
            name: "N".into(),
            fields: vec!["Front".into()],
            templates: vec![CardTemplate {
                name: "Card 1".into(),
                question_format: "q".into(),
                answer_format: "a".into(),
                ord: 0,
            }],
            css: String::new(),
            sort_field_index: 0,
            kind: NoteKind::Normal,
            original_stock_kind: None,
            field_tags: vec![None],
            template_ordinals: vec![0],
            raw_config: Some(b"future-other".to_vec()),
            raw_json: Some(
                r#"{"id":77,"name":"N","type":0,"css":"","flds":[{"name":"Front","ord":0,"_rankiOther":"6669656c642d6f74686572"}],"tmpls":[{"name":"Card 1","ord":0,"qfmt":"q","afmt":"a","_rankiOther":"74656d706c6174652d6f74686572"}]}"#
                    .into(),
            ),
        };
        let json = models_to_json(&[model]).to_string();
        let restored = models_from_json(&json).expect("models");
        assert_eq!(
            restored[0].raw_config.as_deref(),
            Some(b"future-other".as_slice())
        );
        assert!(contains(
            &field_config_for(&restored[0], 0, None),
            b"field-other"
        ));
        assert!(contains(
            &template_config_for(
                &restored[0],
                TemplatePayload::new(0, "q", "a"),
            ),
            b"template-other"
        ));
    }

    #[test]
    fn stock_models_get_default_latex_in_json_and_proto() {
        for kind in StockModelKind::ALL {
            let mut model = kind.definition();
            model.id = 42;
            let json = models_to_json(&[model.clone()]);
            let entry = &json["42"];
            assert_eq!(entry["latexPre"], json!(STOCK_LATEX_PRE), "{kind:?}");
            assert_eq!(entry["latexPost"], json!(STOCK_LATEX_POST), "{kind:?}");
            let proto = notetype_config_for(&model);
            assert!(contains(&proto, STOCK_LATEX_PRE.as_bytes()), "{kind:?}");
            assert!(contains(&proto, STOCK_LATEX_POST.as_bytes()), "{kind:?}");
        }
    }

    #[test]
    fn stock_models_with_empty_stored_latex_keep_it() {
        let mut model = StockModelKind::Basic.definition();
        model.id = 43;
        model.raw_json = Some(
            r#"{"id":43,"name":"Basic","type":0,"css":"","latexPre":"","latexPost":"","flds":[],"tmpls":[]}"#
                .to_owned(),
        );
        let json = models_to_json(&[model.clone()]);
        assert_eq!(json["43"]["latexPre"], json!(""));
        assert_eq!(json["43"]["latexPost"], json!(""));
        assert!(!contains(
            &notetype_config_for(&model),
            STOCK_LATEX_PRE.as_bytes()
        ));
    }

    #[test]
    fn custom_latex_round_trips_unchanged() {
        let mut model = StockModelKind::Basic.definition();
        model.id = 44;
        model.name = "Custom".to_owned();
        model.original_stock_kind = None;
        model.raw_json = Some(
            r#"{"id":44,"name":"Custom","type":0,"css":"","latexPre":"CUSTOMPRE\n","latexPost":"CUSTOMPOST","flds":[],"tmpls":[]}"#
                .to_owned(),
        );
        let json = models_to_json(&[model.clone()]);
        assert_eq!(json["44"]["latexPre"], json!("CUSTOMPRE\n"));
        assert_eq!(json["44"]["latexPost"], json!("CUSTOMPOST"));
        let proto = notetype_config_for(&model);
        assert!(contains(&proto, b"CUSTOMPRE\n"));
        assert!(contains(&proto, b"CUSTOMPOST"));
        assert!(!contains(&proto, STOCK_LATEX_PRE.as_bytes()));
    }
}
