//! Export normalization over real collection snapshots.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use prost::Message;
use prost_reflect::DynamicMessage;
use ranki_model::Store as _;
use rusqlite::Connection;
use rusqlite::hooks::AuthAction;
use rusqlite::hooks::AuthContext;
use rusqlite::hooks::Authorization;
use serde_json::Value;

use crate::media::MediaFile;
use crate::package::collection::normalize_col_metadata;
use crate::package::collection::normalize_pending_usns;
use crate::proto::message;
use crate::schema::open_or_create;

use super::media::MEDIA_ENTRIES;
use super::media::MediaMappingBuilder;
use super::normalize_export_collection;
use super::version::PackageVersion;

fn metadata_db(value: &str) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE col (
            id INTEGER PRIMARY KEY, conf TEXT NOT NULL,
            models TEXT NOT NULL, decks TEXT NOT NULL,
            dconf TEXT NOT NULL, tags TEXT NOT NULL
         );",
    )
    .unwrap();
    conn.execute("INSERT INTO col VALUES (1, ?1, ?1, ?1, ?1, ?1)", [value])
        .unwrap();
    conn
}

fn col_value(conn: &Connection, key: &str) -> Value {
    let raw: String = conn
        .query_row(&format!("SELECT {key} FROM col WHERE id = 1"), [], |row| {
            row.get(0)
        })
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn update_counter(conn: &mut Connection) -> Arc<AtomicUsize> {
    let updates = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&updates);
    conn.authorizer(Some(move |context: AuthContext<'_>| {
        let is_update = matches!(context.action, AuthAction::Update { .. });
        is_update.then(|| counted.fetch_add(1, Ordering::Relaxed));
        Authorization::Allow
    }))
    .unwrap();
    updates
}

#[test]
fn clean_snapshot_skips_normalization_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clean.anki2");
    open_or_create(&path, None).unwrap();
    {
        let mut store = ranki_storage::Collection::open(&path).unwrap();
        store
            .add_note(&ranki_model::NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }
    let mut connection = open_or_create(&path, None).unwrap();
    let writes = update_counter(&mut connection);
    normalize_export_collection(&connection, true, true, false, false).unwrap();
    assert_eq!(writes.load(Ordering::Relaxed), 0);
}

#[test]
fn dirty_snapshot_resets_study_counters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counters.anki2");
    open_or_create(&path, None).unwrap();
    {
        let mut store = ranki_storage::Collection::open(&path).unwrap();
        store
            .add_note(&ranki_model::NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }
    let connection = open_or_create(&path, None).unwrap();
    let raw: String = connection
        .query_row("SELECT decks FROM col WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    let mut decks: serde_json::Value = serde_json::from_str(&raw).unwrap();
    decks["1"]["newToday"] = serde_json::json!([1, 2]);
    connection
        .execute(
            "UPDATE col SET decks = ?1 WHERE id = 1",
            [decks.to_string()],
        )
        .unwrap();
    normalize_export_collection(&connection, false, true, true, false).unwrap();
    let decks: serde_json::Value = serde_json::from_str(
        &connection
            .query_row("SELECT decks FROM col WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(decks["1"]["newToday"], serde_json::json!([0, 0]));
}

#[test]
fn dirty_snapshot_prunes_unreferenced_configs_when_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("configs.anki2");
    open_or_create(&path, None).unwrap();
    {
        let mut store = ranki_storage::Collection::open(&path).unwrap();
        store
            .add_note(&ranki_model::NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
    }
    let connection = open_or_create(&path, None).unwrap();
    let raw: String = connection
        .query_row("SELECT dconf FROM col WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    let mut configs: serde_json::Value = serde_json::from_str(&raw).unwrap();
    configs["9"] = configs["1"].clone();
    connection
        .execute(
            "UPDATE col SET dconf = ?1 WHERE id = 1",
            [configs.to_string()],
        )
        .unwrap();
    normalize_export_collection(&connection, true, true, true, false).unwrap();
    let configs: serde_json::Value = serde_json::from_str(
        &connection
            .query_row("SELECT dconf FROM col WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
    )
    .unwrap();
    assert!(configs.get("9").is_none());
}

#[test]
fn dirty_snapshot_canonicalizes_tag_whitespace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.anki2");
    open_or_create(&path, None).unwrap();
    {
        let mut store = ranki_storage::Collection::open(&path).unwrap();
        store
            .add_note(&ranki_model::NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: vec!["foo".to_owned(), "bar".to_owned()],
            })
            .unwrap();
    }
    let connection = open_or_create(&path, None).unwrap();
    connection
        .execute("UPDATE notes SET tags = 'foo  bar'", [])
        .unwrap();
    normalize_export_collection(&connection, false, true, true, false).unwrap();
    let tags: String = connection
        .query_row("SELECT tags FROM notes LIMIT 1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tags, " foo bar ");
}

#[test]
fn dirty_snapshot_still_runs_normalization() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dirty.anki2");
    let connection = open_or_create(&path, None).unwrap();
    connection
        .execute("INSERT INTO graves (usn, oid, type) VALUES (0, 99, 1)", [])
        .unwrap();
    normalize_export_collection(&connection, true, true, true, false).unwrap();
    let graves: i64 = connection
        .query_row("SELECT COUNT(*) FROM graves", [], |row| row.get(0))
        .unwrap();
    assert_eq!(graves, 0);
}

#[test]
fn pending_usn_normalization_skips_tables_without_negative_rows() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, usn INTEGER NOT NULL);
         CREATE TABLE cards (id INTEGER PRIMARY KEY, usn INTEGER NOT NULL);",
    )
    .unwrap();
    conn.execute("INSERT INTO notes VALUES (1, 0)", []).unwrap();
    conn.execute("INSERT INTO cards VALUES (1, 2)", []).unwrap();
    let updates = update_counter(&mut conn);

    normalize_pending_usns(&conn).unwrap();

    assert_eq!(updates.load(Ordering::Relaxed), 0);
    let usn: i64 = conn
        .query_row("SELECT usn FROM notes WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(usn, 0);
}

#[test]
fn pending_usn_normalization_still_rewrites_negative_rows() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, usn INTEGER NOT NULL);
         CREATE TABLE cards (id INTEGER PRIMARY KEY, usn INTEGER NOT NULL);",
    )
    .unwrap();
    conn.execute("INSERT INTO notes VALUES (1, -1)", [])
        .unwrap();
    conn.execute("INSERT INTO cards VALUES (1, 0)", []).unwrap();
    let updates = update_counter(&mut conn);

    normalize_pending_usns(&conn).unwrap();

    assert_eq!(updates.load(Ordering::Relaxed), 1);
    let usn: i64 = conn
        .query_row("SELECT usn FROM notes WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(usn, 0);
}

#[test]
fn metadata_normalization_skips_already_normalized_values() {
    let value = r#"{"nested":[{"keep":2,"usn":-1.0}],"usn":-1.0}"#;
    let mut conn = metadata_db(value);
    let updates = update_counter(&mut conn);

    normalize_col_metadata(&conn).unwrap();

    assert_eq!(updates.load(Ordering::Relaxed), 0);
    assert_eq!(
        col_value(&conn, "conf"),
        serde_json::from_str::<Value>(value).unwrap()
    );
}

#[test]
fn metadata_normalization_still_rewrites_negative_usns() {
    let conn = metadata_db(r#"{"nested":[{"keep":2,"usn":-1}],"usn":-1}"#);

    normalize_col_metadata(&conn).unwrap();

    let expected = serde_json::json!({
        "nested": [{"keep": 2, "usn": 0}],
        "usn": 0,
    });
    assert_eq!(col_value(&conn, "conf"), expected);
    assert_eq!(col_value(&conn, "models"), expected);
    assert_eq!(col_value(&conn, "decks"), expected);
    assert_eq!(col_value(&conn, "dconf"), expected);
    assert_eq!(col_value(&conn, "tags"), expected);
}

/// Field 900 as a varint and field 901 as a length-delimited value: numbers a
/// newer Anki could add without telling this build about them.
const FUTURE_VARINT_FIELD: [u8; 3] = [0xA0, 0x38, 0x07];
const FUTURE_BYTES_FIELD: [u8; 7] = [0xAA, 0x38, 0x04, b'n', b'e', b'x', b't'];

#[test]
fn unknown_media_mapping_fields_survive_a_round_trip() {
    let mut builder = MediaMappingBuilder::new(PackageVersion::Latest);
    let file = MediaFile {
        name: "pic.png".to_owned(),
        path: PathBuf::from("pic.png"),
    };
    builder.push(&file, b"image").unwrap();
    let mut bytes = builder.finish().unwrap();
    bytes.extend_from_slice(&FUTURE_VARINT_FIELD);
    bytes.extend_from_slice(&FUTURE_BYTES_FIELD);

    let decoded =
        DynamicMessage::decode(message(MEDIA_ENTRIES), bytes.as_slice())
            .unwrap();
    let mut reencoded = Vec::new();
    decoded.encode(&mut reencoded).unwrap();

    assert_eq!(reencoded, bytes);
}
