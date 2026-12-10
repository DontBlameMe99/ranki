#![expect(clippy::expect_used, reason = "test fixtures panic when setup fails")]
//! Card-type compatibility tests for decoded note types and card generation.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use ranki_model::NewNote;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_storage::Collection;
use ranki_storage::register_collations;
use rusqlite::Connection;
use rusqlite::params;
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

fn ordinals(store: &Collection, ids: &[i64]) -> Vec<u16> {
    let mut values = ids
        .iter()
        .map(|id| store.card(*id).expect("card").expect("exists").ordinal)
        .collect::<Vec<_>>();
    values.sort_unstable();
    values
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
