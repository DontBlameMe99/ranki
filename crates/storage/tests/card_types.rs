#![expect(clippy::expect_used, reason = "test fixtures panic when setup fails")]
//! Card-type compatibility tests for decoded note types and card generation.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::slice;

use ranki_model::NewNote;
use ranki_model::NoteKind;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_model::parse_image_occlusion_field;
use ranki_storage::Collection;
use ranki_storage::register_collations;
use rusqlite::Connection;
use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

const SCHEMA18: &str = "
CREATE TABLE col (
    id INTEGER PRIMARY KEY, crt INTEGER NOT NULL, mod INTEGER NOT NULL,
    scm INTEGER NOT NULL, ver INTEGER NOT NULL, dty INTEGER NOT NULL,
    usn INTEGER NOT NULL, ls INTEGER NOT NULL, conf TEXT NOT NULL,
    models TEXT NOT NULL, decks TEXT NOT NULL, dconf TEXT NOT NULL,
    tags TEXT NOT NULL
);
CREATE TABLE notetypes (
    id INTEGER PRIMARY KEY, name TEXT NOT NULL COLLATE unicase,
    mtime_secs INTEGER NOT NULL, usn INTEGER NOT NULL, config BLOB NOT NULL
);
CREATE UNIQUE INDEX idx_notetypes_name ON notetypes (name);
CREATE TABLE fields (
    ntid INTEGER NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL COLLATE unicase,
    config BLOB NOT NULL, PRIMARY KEY (ntid, ord)
) WITHOUT ROWID;
CREATE TABLE templates (
    ntid INTEGER NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL COLLATE unicase,
    mtime_secs INTEGER NOT NULL, usn INTEGER NOT NULL, config BLOB NOT NULL,
    PRIMARY KEY (ntid, ord)
) WITHOUT ROWID;
CREATE TABLE notes (
    id INTEGER PRIMARY KEY, guid TEXT NOT NULL, mid INTEGER NOT NULL,
    mod INTEGER NOT NULL, usn INTEGER NOT NULL, tags TEXT NOT NULL,
    flds TEXT NOT NULL, sfld INTEGER NOT NULL, csum INTEGER NOT NULL,
    flags INTEGER NOT NULL, data TEXT NOT NULL
);
CREATE TABLE cards (
    id INTEGER PRIMARY KEY, nid INTEGER NOT NULL, did INTEGER NOT NULL,
    ord INTEGER NOT NULL, mod INTEGER NOT NULL, usn INTEGER NOT NULL,
    type INTEGER NOT NULL, queue INTEGER NOT NULL, due INTEGER NOT NULL,
    ivl INTEGER NOT NULL, factor INTEGER NOT NULL, reps INTEGER NOT NULL,
    lapses INTEGER NOT NULL, left INTEGER NOT NULL, odue INTEGER NOT NULL,
    odid INTEGER NOT NULL, flags INTEGER NOT NULL, data TEXT NOT NULL
);
CREATE TABLE revlog (
    id INTEGER PRIMARY KEY, cid INTEGER NOT NULL, usn INTEGER NOT NULL,
    ease INTEGER NOT NULL, ivl INTEGER NOT NULL, lastIvl INTEGER NOT NULL,
    factor INTEGER NOT NULL, time INTEGER NOT NULL, type INTEGER NOT NULL
);
CREATE TABLE graves (usn INTEGER NOT NULL, oid INTEGER NOT NULL, type INTEGER NOT NULL);
";

fn fixture() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("collection.anki2");
    Collection::create(&path).expect("create");
    (dir, path)
}

fn schema18(path: &Path) -> Connection {
    let _ = fs::remove_file(path);
    let conn = Connection::open(path).expect("open");
    register_collations(&conn).expect("collations");
    conn.execute_batch(SCHEMA18).expect("schema");
    conn.execute(
        "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
         VALUES (1, 0, 0, 0, 18, 0, 0, 0, ?1, '', ?2, '{}', '{}')",
        params![
            json!({"nextPos": 1}).to_string(),
            json!({"1": {"id": 1, "name": "Default", "conf": 1}}).to_string(),
        ],
    )
    .expect("col");
    conn
}

fn pb_varint(field: u32, value: u64) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(field.saturating_mul(8)).expect("tag")];
    let mut rest = value;
    while rest >= 0x80 {
        let byte = u8::try_from(rest & 0x7f).expect("byte") | 0x80;
        bytes.push(byte);
        rest >>= 7;
    }
    bytes.push(u8::try_from(rest).expect("byte"));
    bytes
}

fn pb_length(value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut rest = value;
    while rest >= 0x80 {
        bytes.push(u8::try_from(rest & 0x7f).expect("byte") | 0x80);
        rest >>= 7;
    }
    bytes.push(u8::try_from(rest).expect("byte"));
    bytes
}

fn pb_string(field: u32, text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut tag = u64::from(field).saturating_mul(8).saturating_add(2);
    while tag >= 0x80 {
        bytes.push(u8::try_from(tag & 0x7f).expect("byte") | 0x80);
        tag >>= 7;
    }
    bytes.push(u8::try_from(tag).expect("byte"));
    bytes.extend_from_slice(&pb_length(
        u64::try_from(text.len()).expect("length"),
    ));
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

fn pb_bytes(field: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut tag = u64::from(field).saturating_mul(8).saturating_add(2);
    while tag >= 0x80 {
        out.push(u8::try_from(tag & 0x7f).expect("byte") | 0x80);
        tag >>= 7;
    }
    out.push(u8::try_from(tag).expect("byte"));
    out.extend_from_slice(&pb_length(
        u64::try_from(bytes.len()).expect("length"),
    ));
    out.extend_from_slice(bytes);
    out
}

#[expect(
    clippy::too_many_arguments,
    reason = "fixture rows mirror the normalized Anki tables"
)]
fn insert_model(
    conn: &Connection,
    id: i64,
    name: &str,
    config: Vec<u8>,
    fields: &[(&str, Vec<u8>)],
    templates: &[(&str, Vec<u8>)],
) {
    conn.execute(
        "INSERT INTO notetypes (id, name, mtime_secs, usn, config) VALUES (?1, ?2, 0, 0, ?3)",
        params![id, name, SqlValue::Blob(config)],
    )
    .expect("notetype");
    for (ord, (field, config)) in fields.iter().enumerate() {
        conn.execute(
            "INSERT INTO fields (ntid, ord, name, config) VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                i64::try_from(ord).expect("ord"),
                field,
                SqlValue::Blob(config.clone())
            ],
        )
        .expect("field");
    }
    for (ord, (name, config)) in templates.iter().enumerate() {
        conn.execute(
            "INSERT INTO templates (ntid, ord, name, mtime_secs, usn, config)
             VALUES (?1, ?2, ?3, 0, 0, ?4)",
            params![
                id,
                i64::try_from(ord).expect("ord"),
                name,
                SqlValue::Blob(config.clone())
            ],
        )
        .expect("template");
    }
}

fn ordinals(store: &Collection, ids: &[i64]) -> Vec<u16> {
    let mut values = ids
        .iter()
        .map(|id| store.card(*id).expect("card").expect("exists").ordinal)
        .collect::<Vec<_>>();
    values.sort_unstable();
    values
}

#[test]
fn stock_models_are_installed_with_fresh_ids() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let first = store.ensure_model(StockModelKind::Cloze).expect("install");
    assert_ne!(first.id, 0);
    assert_eq!(first.kind, NoteKind::Cloze);
    let again = store.ensure_model(StockModelKind::Cloze).expect("existing");
    assert_eq!(again.id, first.id);
    let models = store.models().expect("models");
    let installed = models
        .iter()
        .find(|model| model.id == first.id)
        .expect("stored");
    assert_eq!(installed.fields, ["Text", "Back Extra"]);
    assert_eq!(installed.field_tags, [Some(0), Some(1)]);
}

#[test]
fn reversed_stock_model_creates_two_cards_with_explicit_ordinals() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicAndReversed)
        .expect("model");
    let note = NewNote {
        model_id: model.id,
        deck_id: 1,
        fields: vec!["front".into(), "back".into()],
        tags: Vec::new(),
    };
    let ids = store.add_note(&note).expect("add");
    assert_eq!(ids.len(), 2);
    assert_eq!(ordinals(&store, &ids), [0, 1]);
}

#[test]
fn card_ids_for_note_returns_only_that_notes_cards_in_id_order() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicAndReversed)
        .expect("model");
    let target = NewNote {
        model_id: model.id,
        deck_id: 1,
        fields: vec!["front".into(), "back".into()],
        tags: Vec::new(),
    };
    let target_ids = store.add_note(&target).expect("target note");
    assert_eq!(target_ids.len(), 2);
    let other_ids = store
        .add_note(&NewNote {
            model_id: 1,
            fields: vec!["other".into(), "back".into()],
            ..target
        })
        .expect("other note");
    assert_eq!(other_ids.len(), 1);
    let note_id = store
        .card(target_ids[0])
        .expect("target card")
        .expect("exists")
        .note_id;

    let mut expected = target_ids;
    expected.sort_unstable();
    assert_eq!(
        store.card_ids_for_note(note_id).expect("card ids"),
        expected
    );
    assert_eq!(
        store.card_ids_for_note(i64::MAX).expect("missing note"),
        Vec::<i64>::new()
    );

    let conn = Connection::open(&path).expect("query connection");
    let mut statement = conn
        .prepare("EXPLAIN QUERY PLAN SELECT id FROM cards WHERE nid = ?1 ORDER BY id")
        .expect("prepare");
    let plan = statement
        .query_map(params![note_id], |row| row.get::<_, String>(3))
        .expect("plan")
        .map(|row| row.expect("plan step"))
        .collect::<Vec<_>>();
    assert!(
        plan.iter().any(|step| step.contains("ix_cards_nid")),
        "{plan:?}"
    );
}

#[test]
fn cloze_generates_one_card_per_distinct_positive_ordinal() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.ensure_model(StockModelKind::Cloze).expect("model");
    let note = NewNote {
        model_id: model.id,
        deck_id: 1,
        fields: vec![
            "{{c3::three}} {{c1::one::hint}} {{c0::never}}".into(),
            "extra".into(),
        ],
        tags: Vec::new(),
    };
    let ids = store.add_note(&note).expect("add");
    assert_eq!(ids.len(), 2);
    assert_eq!(ordinals(&store, &ids), [0, 2]);
}

#[test]
fn cloze_positions_follow_the_generated_cards_not_the_ordinals() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.ensure_model(StockModelKind::Cloze).expect("model");
    let high = NewNote {
        model_id: model.id,
        deck_id: 1,
        fields: vec!["{{c3::only}}".into(), "extra".into()],
        tags: Vec::new(),
    };
    let low = NewNote {
        fields: vec!["{{c1::first}}".into(), "extra".into()],
        ..high.clone()
    };
    let first = store.add_note(&high).expect("add");
    assert_eq!(ordinals(&store, &first), [2]);
    let second = store.add_note(&low).expect("add");
    assert_eq!(ordinals(&store, &second), [0]);
    let first_card = store.card(first[0]).expect("card").expect("stored");
    let second_card = store.card(second[0]).expect("card").expect("stored");
    assert_eq!(second_card.due, first_card.due.saturating_add(1));
}

#[test]
fn image_occlusion_markers_survive_field_encoding() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::ImageOcclusion)
        .expect("model");
    let occlusion = concat!(
        "{{c1::image-occlusion:rect:left=.1:top=.2:width=.3:height=.4}}<br>",
        "{{c2::image-occlusion:text:text=label:fs=14}}",
    )
    .to_owned();
    let note = NewNote {
        model_id: model.id,
        deck_id: 1,
        fields: vec![
            occlusion.clone(),
            "<img src=\"diagram.png\">".into(),
            String::new(),
            String::new(),
            String::new(),
        ],
        tags: Vec::new(),
    };
    let ids = store.add_note(&note).expect("add");
    assert_eq!(ordinals(&store, &ids), [0, 1]);
    let note_id = store.card(ids[0]).expect("card").expect("exists").note_id;
    let stored = store.note(note_id).expect("note").expect("exists");
    assert_eq!(stored.fields[0], occlusion);
    assert_eq!(stored.fields[1], "<img src=\"diagram.png\">");
    let parsed = parse_image_occlusion_field(&stored.fields[0]);
    assert_eq!(parsed.shapes.len(), 2);
}

#[test]
fn every_stock_kind_installs_once_and_persists() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let mut ids = Vec::new();
    for kind in StockModelKind::ALL {
        let model = store.ensure_model(kind).expect("install");
        assert!(model.id > 0);
        assert_eq!(model.name, kind.name());
        assert_eq!(store.ensure_model(kind).expect("existing").id, model.id);
        ids.push(model.id);
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 6);
    let names = store
        .models()
        .expect("models")
        .into_iter()
        .map(|model| model.name)
        .collect::<Vec<_>>();
    for kind in StockModelKind::ALL {
        assert!(names.iter().any(|name| name == kind.name()));
    }
}

#[test]
fn a_new_collection_starts_with_ankis_stock_note_types() {
    let (_dir, path) = fixture();
    let store = Collection::open(&path).expect("open");
    let mut names = store
        .models()
        .expect("models")
        .into_iter()
        .map(|model| model.name)
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            "Basic",
            "Basic (and reversed card)",
            "Basic (optional reversed card)",
            "Basic (type in the answer)",
            "Cloze",
            "Image Occlusion",
        ]
    );
}

#[test]
fn schema18_destination_gets_notetype_table_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("modern-install.anki2");
    drop(schema18(&path));
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::ImageOcclusion)
        .expect("install");
    let stored = store
        .models()
        .expect("models")
        .into_iter()
        .find(|entry| entry.id == model.id)
        .expect("stored");
    assert!(stored.is_image_occlusion());
    assert_eq!(stored.fields.len(), 5);
    assert_eq!(
        stored.field_tags,
        [Some(0), Some(1), Some(2), Some(3), Some(4)]
    );
    assert_eq!(stored.templates.len(), 1);
    assert!(
        stored.templates[0]
            .question_format
            .contains("{{cloze:Occlusion}}")
    );
    assert_eq!(
        store
            .ensure_model(StockModelKind::ImageOcclusion)
            .expect("again")
            .id,
        model.id
    );

    let conn = Connection::open(&path).expect("open");
    register_collations(&conn).expect("collations");
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM notetypes", [], |row| row.get(0))
        .expect("count");
    assert_eq!(rows, 1);
    let fields: i64 = conn
        .query_row("SELECT COUNT(*) FROM fields", [], |row| row.get(0))
        .expect("count");
    assert_eq!(fields, 5);
    let models: String = conn
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("models");
    assert_eq!(models, "");
}

#[test]
fn schema18_models_keep_kind_stock_kind_tags_ords_and_raw_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("modern.anki2");
    let conn = schema18(&path);
    let mut config = pb_varint(1, 1);
    config.extend(pb_varint(9, 5));
    config.extend(pb_string(3, ".cloze { color: blue; }"));
    let unknown = b"future".to_vec();
    let mut req = pb_varint(1, 0);
    req.extend(pb_varint(2, 1));
    req.extend(pb_varint(3, 0));
    config.extend(pb_bytes(8, &req));
    config.extend(pb_string(255, "future"));
    insert_model(
        &conn,
        42,
        "Cloze",
        config.clone(),
        &[("Text", Vec::new()), ("Back Extra", Vec::new())],
        &[("Cloze", {
            let mut blob = pb_string(1, "{{cloze:Text}}");
            blob.extend(pb_string(2, "{{cloze:Text}}<br>{{Back Extra}}"));
            blob
        })],
    );
    drop(conn);

    let store = Collection::open(&path).expect("open");
    let models = store.models().expect("models");
    let model = models.iter().find(|model| model.id == 42).expect("model");
    assert_eq!(model.kind, NoteKind::Cloze);
    assert_eq!(model.original_stock_kind, Some(5));
    assert_eq!(model.field_tags, [Some(0), Some(1)]);
    assert_eq!(model.templates[0].ord, 0);
    assert_eq!(model.css, ".cloze { color: blue; }");
    assert_eq!(model.raw_config.as_deref(), Some(unknown.as_slice()));
    let json = ranki_storage::models_to_json(slice::from_ref(model));
    assert_eq!(json["42"]["req"], serde_json::json!([[0, "any", [0]]]));
}

#[test]
fn cloze_tags_keep_the_extra_field_when_the_text_field_is_not_first() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("cloze-order.anki2");
    let conn = schema18(&path);
    insert_model(
        &conn,
        7,
        "Cloze",
        {
            let mut config = pb_varint(1, 1);
            config.extend(pb_string(3, ".cloze {}"));
            config
        },
        &[("Back Extra", Vec::new()), ("Text", Vec::new())],
        &[("Cloze", {
            let mut blob = pb_string(1, "{{cloze:Text}}");
            blob.extend(pb_string(2, "{{cloze:Text}}<br>{{Back Extra}}"));
            blob
        })],
    );
    drop(conn);

    let store = Collection::open(&path).expect("open");
    let models = store.models().expect("models");
    let model = models.iter().find(|model| model.id == 7).expect("model");
    assert_eq!(model.fields, ["Back Extra", "Text"]);
    assert_eq!(model.field_tags, [Some(1), Some(0)]);
}

#[test]
fn model_with_no_templates_adds_a_note_without_crashing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("worldflags.anki2");
    let conn = schema18(&path);
    insert_model(
        &conn,
        1_342_703_682_212,
        "Basic_",
        pb_string(3, ".card {}"),
        &[("Front", Vec::new()), ("Back", Vec::new())],
        &[],
    );
    drop(conn);

    let mut store = Collection::open(&path).expect("open");
    let model = store
        .models()
        .expect("models")
        .into_iter()
        .find(|model| model.name == "Basic_")
        .expect("Basic_");
    assert_eq!(model.templates, [] as [ranki_model::CardTemplate; 0]);
    let note = NewNote {
        model_id: model.id,
        deck_id: 1,
        fields: vec!["flag".into(), "answer".into()],
        tags: Vec::new(),
    };
    assert_eq!(store.add_note(&note).expect("add"), [] as [i64; 0]);
}

#[test]
fn models_to_json_keeps_raw_config_for_export() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("export.anki2");
    let conn = schema18(&path);
    let mut config = pb_varint(1, 0);
    config.extend(pb_string(3, ".card {}"));
    let unknown = b"future".to_vec();
    config.extend(pb_string(255, "future"));
    insert_model(
        &conn,
        7,
        "Basic",
        config.clone(),
        &[
            ("Front", {
                let mut field = pb_varint(1, 1);
                field.extend(pb_string(3, "Courier"));
                field.extend(pb_varint(4, 14));
                field.extend(pb_string(5, "Prompt"));
                field.extend(pb_varint(10, 7));
                field.extend(pb_string(255, "field-extra"));
                field
            }),
            ("Back", Vec::new()),
        ],
        &[("Card 1", pb_string(1, "{{Front}}"))],
    );
    drop(conn);

    let conn = Connection::open(&path).expect("reopen");
    register_collations(&conn).expect("collations");
    let models = ranki_storage::models_from_tables_with_prefix(&conn, "main")
        .expect("models");
    let json = ranki_storage::models_to_json(&models);
    let entry = json.get("7").expect("entry");
    assert_eq!(entry.get("type").and_then(Value::as_i64), Some(0));
    assert_eq!(
        entry
            .get("_rankiRawConfig")
            .and_then(Value::as_str)
            .map(ranki_model::decode_hex),
        Some(Some(unknown))
    );
    assert_eq!(entry.get("css").and_then(Value::as_str), Some(".card {}"));
    let front = entry.get("flds").and_then(Value::as_array).expect("fields");
    assert_eq!(front[0]["sticky"], serde_json::json!(true));
    assert_eq!(front[0]["font"], serde_json::json!("Courier"));
    assert_eq!(front[0]["size"], serde_json::json!(14));
    assert_eq!(front[0]["description"], serde_json::json!("Prompt"));
    assert_eq!(front[0]["tag"], serde_json::json!(7));
    assert_eq!(
        front[0]["_rankiOther"]
            .as_str()
            .and_then(ranki_model::decode_hex),
        Some(b"field-extra".to_vec())
    );
}

#[test]
fn schema18_notes_use_the_config_table_for_new_positions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("modern-notes.anki2");
    drop(schema18(&path));
    let conn = Connection::open(&path).expect("open");
    conn.execute_batch(
        "UPDATE col SET conf = '';
         CREATE TABLE config (KEY text NOT NULL PRIMARY KEY, usn integer NOT NULL,
             mtime_secs integer NOT NULL, val blob NOT NULL) WITHOUT ROWID;
         INSERT INTO config (key, usn, mtime_secs, val) VALUES ('nextPos', 0, 0, CAST('7' AS BLOB));",
    )
    .expect("config table");
    drop(conn);

    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::Basic)
        .expect("install basic");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["front".to_owned(), "back".to_owned()],
            tags: Vec::new(),
        })
        .expect("add note writes to a schema-18 collection");
    let card = store.card(cards[0]).expect("card").expect("stored");
    assert_eq!(card.due, 7);

    let conn = Connection::open(&path).expect("open");
    let stored: Vec<u8> = conn
        .query_row("SELECT val FROM config WHERE key = 'nextPos'", [], |row| {
            row.get(0)
        })
        .expect("nextPos");
    assert_eq!(stored, b"8".to_vec());
    let collection_json: String = conn
        .query_row("SELECT conf FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("conf");
    assert!(collection_json.is_empty(), "col.conf must stay untouched");
}

#[test]
fn editing_a_note_with_legacy_conditional_cards_preserves_them() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicOptionalReversed)
        .expect("model");
    let ids = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec![
                "front".to_owned(),
                "back".to_owned(),
                "yes".to_owned(),
            ],
            tags: Vec::new(),
        })
        .expect("add note");
    assert_eq!(ordinals(&store, &ids), [0, 1]);
    let note_id = store.card(ids[0]).expect("card").expect("exists").note_id;
    let mut note = store.note(note_id).expect("note").expect("exists");
    note.fields[2].clear();
    store
        .update_note_checked(&note, None, None)
        .expect("edit keeps legacy card rows");
    assert_eq!(ordinals(&store, &ids), [0, 1]);
}

#[test]
fn stock_install_reuses_a_canonical_name_with_stale_stock_metadata() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("stale-stock.anki2");
    let conn = schema18(&path);
    let mut config = pb_varint(1, 1);
    config.extend(pb_varint(9, 1));
    insert_model(
        &conn,
        42,
        StockModelKind::BasicAndReversed.name(),
        config,
        &[("Front", Vec::new()), ("Back", Vec::new())],
        &[("Card 1", Vec::new()), ("Card 2", Vec::new())],
    );
    drop(conn);

    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicAndReversed)
        .expect("reuse existing name");
    assert_eq!(model.id, 42);
    assert_eq!(store.models().expect("models").len(), 1);
}

fn custom_model(name: &str) -> ranki_model::NoteModel {
    let mut model = StockModelKind::Basic.definition();
    name.clone_into(&mut model.name);
    model.original_stock_kind = None;
    model
}

fn note_fields(store: &Collection, note_id: i64) -> Vec<String> {
    store.note(note_id).expect("note").expect("exists").fields
}

#[test]
fn a_created_note_type_takes_a_fresh_id_and_a_free_name() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let created = store.create_model(&custom_model("Vocab")).expect("create");
    assert_ne!(created.id, 0);
    assert_eq!(created.name, "Vocab");
    assert!(created.original_stock_kind.is_none());
    assert!(
        store
            .models()
            .expect("models")
            .iter()
            .any(|model| model.id == created.id)
    );

    let stored = store.models().expect("models").len();
    let refused = store
        .create_model(&custom_model("VOCAB"))
        .expect_err("a name the collection holds is refused")
        .to_string();
    assert_eq!(
        refused, "invalid data: A note type named Vocab already exists",
        "the refusal names the note type that holds the name"
    );
    assert_eq!(store.models().expect("models").len(), stored);
    store.create_model(&custom_model("Café")).expect("create");
    assert!(
        store.create_model(&custom_model("CAFÉ")).is_err(),
        "the fold is not ASCII only"
    );
}

#[test]
fn a_note_type_definition_is_validated() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");

    let mut nameless = custom_model("Vocab");
    nameless.name = String::from("  ");
    assert!(store.create_model(&nameless).is_err(), "empty name");

    let mut fieldless = custom_model("Vocab");
    fieldless.fields.clear();
    assert!(store.create_model(&fieldless).is_err(), "no field");

    let mut cardless = custom_model("Vocab");
    cardless.templates.clear();
    cardless.template_ordinals.clear();
    assert!(store.create_model(&cardless).is_err(), "no card template");

    let mut cloze = StockModelKind::Cloze.definition();
    cloze.name = String::from("Clozey");
    cloze.templates.push(cloze.templates[0].clone());
    cloze.template_ordinals.push(1);
    assert!(
        store.create_model(&cloze).is_err(),
        "a cloze type has one card"
    );

    let mut duplicate = custom_model("Duplicates");
    duplicate.fields = vec!["Front".into(), "front".into()];
    let created = store.create_model(&duplicate).expect("duplicate names");
    assert_eq!(created.fields, ["Front", "front+"]);
}

#[test]
fn a_new_field_starts_empty_on_every_note() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.create_model(&custom_model("Vocab")).expect("create");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["hola".into(), "hello".into()],
            tags: Vec::new(),
        })
        .expect("add");
    let note_id = store.card(cards[0]).expect("card").expect("exists").note_id;

    let mut edited = model.clone();
    edited.fields.push(String::from("Extra"));
    edited.templates[0].answer_format = String::from("{{FrontSide}}{{Extra}}");
    store.update_model(&edited).expect("update");

    assert_eq!(note_fields(&store, note_id), ["hola", "hello", ""]);
    let stored = store
        .models()
        .expect("models")
        .into_iter()
        .find(|entry| entry.id == model.id)
        .expect("stored");
    assert_eq!(stored.fields, ["Front", "Back", "Extra"]);
    assert_eq!(stored.templates[0].answer_format, "{{FrontSide}}{{Extra}}");
}

#[test]
fn renaming_a_field_keeps_the_note_text_and_follows_it_into_the_templates() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.create_model(&custom_model("Vocab")).expect("create");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["hola".into(), "hello".into()],
            tags: Vec::new(),
        })
        .expect("add");
    let note_id = store.card(cards[0]).expect("card").expect("exists").note_id;
    let sort_before = store
        .note(note_id)
        .expect("note")
        .expect("exists")
        .sort_field;

    let mut edited = model.clone();
    edited.fields[1] = String::from("Answer");
    store.update_model(&edited).expect("rename");

    assert_eq!(note_fields(&store, note_id), ["hola", "hello"]);
    assert_eq!(
        store
            .note(note_id)
            .expect("note")
            .expect("exists")
            .sort_field,
        sort_before
    );
    let stored = store
        .models()
        .expect("models")
        .into_iter()
        .find(|entry| entry.id == model.id)
        .expect("stored");
    assert_eq!(stored.fields, ["Front", "Answer"]);
    assert!(
        stored.templates[0].answer_format.contains("{{Answer}}"),
        "the template follows the field: {}",
        stored.templates[0].answer_format
    );
}

#[test]
fn removing_a_field_drops_its_text_and_its_template_reference() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.create_model(&custom_model("Vocab")).expect("create");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["hola".into(), "hello".into()],
            tags: Vec::new(),
        })
        .expect("add");
    let note_id = store.card(cards[0]).expect("card").expect("exists").note_id;
    let model_id = model.id;

    let mut edited = model;
    edited.fields.remove(1);
    store.update_model(&edited).expect("remove field");

    assert_eq!(note_fields(&store, note_id), ["hola"]);
    let stored = store
        .models()
        .expect("models")
        .into_iter()
        .find(|entry| entry.id == model_id)
        .expect("stored");
    assert_eq!(stored.fields, ["Front"]);
    assert!(
        !stored.templates[0].answer_format.contains("{{Back}}"),
        "the removed reference is gone: {}",
        stored.templates[0].answer_format
    );
    assert_eq!(store.find_cards("").expect("cards").len(), 1);
}

#[test]
fn a_new_card_template_fills_in_cards_for_existing_notes() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.create_model(&custom_model("Vocab")).expect("create");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["hola".into(), "hello".into()],
            tags: Vec::new(),
        })
        .expect("add");
    assert_eq!(cards.len(), 1);

    let mut edited = model;
    edited.templates.push(ranki_model::CardTemplate {
        name: String::from("Card 2"),
        question_format: String::from("{{Back}}"),
        answer_format: String::from("{{Front}}"),
        ord: 1,
    });
    edited.template_ordinals.push(1);
    store.update_model(&edited).expect("add card");

    let after = store
        .browse_cards("")
        .expect("cards")
        .into_iter()
        .map(|card| card.card_id)
        .collect::<Vec<_>>();
    assert_eq!(ordinals(&store, &after), [0, 1]);
}

#[test]
fn removing_a_card_template_deletes_its_cards() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicAndReversed)
        .expect("model");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["front".into(), "back".into()],
            tags: Vec::new(),
        })
        .expect("add");
    assert_eq!(cards.len(), 2);

    let mut edited = model;
    edited.templates.truncate(1);
    edited.template_ordinals.truncate(1);
    store.update_model(&edited).expect("remove card template");

    let left = store.find_cards("").expect("cards");
    assert_eq!(left.len(), 1, "the reverse card is gone");
    assert_eq!(ordinals(&store, &left), [0]);
}

#[test]
fn deleting_a_note_type_deletes_its_notes_and_cards() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store.create_model(&custom_model("Vocab")).expect("create");
    store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["hola".into(), "hello".into()],
            tags: Vec::new(),
        })
        .expect("add");
    assert_eq!(store.find_cards("").expect("cards").len(), 1);

    store.remove_model(model.id).expect("delete");

    assert!(
        !store
            .models()
            .expect("models")
            .iter()
            .any(|entry| entry.id == model.id)
    );
    assert_eq!(store.find_cards("").expect("cards"), [] as [i64; 0]);
    store.close().expect("close");
    let conn = Connection::open(&path).expect("reopen");
    register_collations(&conn).expect("collations");
    let graves: i64 = conn
        .query_row("SELECT COUNT(*) FROM graves", [], |row| row.get(0))
        .expect("graves");
    assert_eq!(graves, 2, "one card and one note grave");
}

#[test]
fn the_last_note_type_is_kept() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let models = store.models().expect("models");
    assert_eq!(models.len(), 6, "a new collection holds Anki's stock set");
    let (only, removed) = models.split_last().expect("stock note types");
    for model in removed {
        store.remove_model(model.id).expect("delete");
    }
    assert!(store.remove_model(only.id).is_err());
    assert_eq!(store.models().expect("models").len(), 1);
}

#[test]
fn models_with_cards_lists_only_the_types_a_card_belongs_to() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let used = store.ensure_model(StockModelKind::Basic).expect("model");
    let unused = store.create_model(&custom_model("Vocab")).expect("create");
    store
        .add_note(&NewNote {
            model_id: used.id,
            deck_id: 1,
            fields: vec!["front".into(), "back".into()],
            tags: Vec::new(),
        })
        .expect("add");

    let ids = store.models_with_cards().expect("usage");

    assert!(ids.contains(&used.id), "the seeded card's type is in use");
    assert!(!ids.contains(&unused.id), "a type without cards is not");
}

#[test]
fn a_schema18_collection_keeps_note_type_edits_in_its_tables() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("table-edits.anki2");
    drop(schema18(&path));

    let mut store = Collection::open(&path).expect("open");
    store
        .ensure_model(StockModelKind::Basic)
        .expect("stock model");
    let model = store.create_model(&custom_model("Vocab")).expect("create");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["hola".into(), "hello".into()],
            tags: Vec::new(),
        })
        .expect("add");
    let note_id = store.card(cards[0]).expect("card").expect("exists").note_id;

    let mut edited = model.clone();
    edited.name = String::from("Vocabulary");
    edited.fields.push(String::from("Extra"));
    store.update_model(&edited).expect("update");

    assert_eq!(note_fields(&store, note_id), ["hola", "hello", ""]);
    let stored = store
        .models()
        .expect("models")
        .into_iter()
        .find(|entry| entry.id == model.id)
        .expect("stored");
    assert_eq!(stored.name, "Vocabulary");
    assert_eq!(stored.fields, ["Front", "Back", "Extra"]);
    store.close().expect("close");
    let conn = Connection::open(&path).expect("reopen");
    register_collations(&conn).expect("collations");
    let field_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM fields WHERE ntid = ?1",
            [model.id],
            |row| row.get(0),
        )
        .expect("fields");
    assert_eq!(field_rows, 3);
    drop(conn);

    let mut store = Collection::open(&path).expect("reopen store");
    store.remove_model(model.id).expect("delete");
    store.close().expect("close");
    let conn = Connection::open(&path).expect("reopen again");
    register_collations(&conn).expect("collations");
    let remaining: i64 = conn
        .query_row("SELECT COUNT(*) FROM notetypes", [], |row| row.get(0))
        .expect("notetypes");
    assert_eq!(remaining, 1, "the stock note type stays");
}

#[test]
fn removing_the_first_card_template_keeps_the_other_cards() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicAndReversed)
        .expect("model");
    let cards = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec!["front".into(), "back".into()],
            tags: Vec::new(),
        })
        .expect("add");
    assert_eq!(ordinals(&store, &cards), [0, 1]);

    // Drop the forward card and keep the reverse one, which is ordinal 1.
    let mut edited = model;
    let _ = edited.templates.remove(0);
    edited.template_ordinals = vec![1];
    store.update_model(&edited).expect("remove first template");

    let left = store.find_cards("").expect("cards");
    assert_eq!(ordinals(&store, &left), [1], "the reverse card stays");
    let stored = store
        .models()
        .expect("models")
        .into_iter()
        .find(|entry| entry.name == StockModelKind::BasicAndReversed.name())
        .expect("stored");
    assert_eq!(stored.template_ordinals, [1], "the surviving ordinal");
    assert_eq!(store.browse_cards("").expect("rows").len(), 1);
}
