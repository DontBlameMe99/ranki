#![expect(clippy::unwrap_used, reason = "test fixtures use unwrap for setup")]

use std::fs;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use ranki_format::export_apkg;
use ranki_format::export_colpkg;
use ranki_format::import_apkg;
use ranki_format::import_colpkg;
use ranki_model::DueCardsQuery;
use ranki_model::Store;
use ranki_storage::Collection as AnkiCollection;
use rusqlite::Connection;
use rusqlite::params;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const TEST_SCHEMA: &str = "
CREATE TABLE col (
    id INTEGER PRIMARY KEY, crt INTEGER NOT NULL, mod INTEGER NOT NULL,
    scm INTEGER NOT NULL, ver INTEGER NOT NULL, dty INTEGER NOT NULL,
    usn INTEGER NOT NULL, ls INTEGER NOT NULL, conf TEXT NOT NULL,
    models TEXT NOT NULL, decks TEXT NOT NULL, dconf TEXT NOT NULL,
    tags TEXT NOT NULL
);
CREATE TABLE notes (
    id INTEGER PRIMARY KEY, guid TEXT NOT NULL, mid INTEGER NOT NULL,
    mod INTEGER NOT NULL, usn INTEGER NOT NULL, tags TEXT NOT NULL,
    flds TEXT NOT NULL, sfld TEXT NOT NULL, csum INTEGER NOT NULL,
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

const DAY_SECS: i64 = 86_400;

#[derive(Clone)]
struct TestNote {
    id: i64,
    guid: String,
    mid: i64,
    fields: String,
}

#[derive(Clone)]
struct TestCard {
    id: i64,
    note_id: i64,
    deck_id: i64,
    ordinal: i32,
}

#[derive(Clone)]
struct Seed {
    notes: Vec<TestNote>,
    cards: Vec<TestCard>,
    revlog: bool,
}

struct Fixture {
    dir: TempDir,
    source: PathBuf,
    media: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.anki2");
        let media = dir.path().join("source-media");
        fs::create_dir_all(&media).unwrap();
        let seed = Seed {
            notes: vec![
                TestNote {
                    id: 1,
                    guid: "guid-a".to_owned(),
                    mid: 1,
                    fields: "front <img src=\"photo.png\">\u{001f}back"
                        .to_owned(),
                },
                TestNote {
                    id: 2,
                    guid: "guid-b".to_owned(),
                    mid: 1,
                    fields: "second\u{001f}answer".to_owned(),
                },
            ],
            cards: vec![
                TestCard {
                    id: 100,
                    note_id: 1,
                    deck_id: 1,
                    ordinal: 0,
                },
                TestCard {
                    id: 101,
                    note_id: 2,
                    deck_id: 1,
                    ordinal: 0,
                },
            ],
            revlog: true,
        };
        write_collection(&source, &seed);
        Self { dir, source, media }
    }

    fn package(&self) -> PathBuf {
        let package = self.dir.path().join("deck.apkg");
        export_apkg(&self.source, &self.media, &package).unwrap();
        package
    }
}

struct SourceMeta {
    models: Value,
    decks: Value,
}

impl SourceMeta {
    fn fixture() -> Self {
        Self {
            models: json!({"1": {"id": 1, "name": "Basic", "did": 1}}),
            decks: json!({"1": {"id": 1, "name": "Default", "conf": 1}}),
        }
    }
}

fn write_collection(path: &Path, seed: &Seed) {
    write_collection_with(path, seed, &SourceMeta::fixture());
}

fn write_collection_with(path: &Path, seed: &Seed, meta: &SourceMeta) {
    let _ = fs::remove_file(path);
    let mut connection = Connection::open(path).unwrap();
    connection.execute_batch(TEST_SCHEMA).unwrap();
    let conf =
        json!({"activeDecks": [1], "curDeck": 1, "curModel": 1}).to_string();
    let models = meta.models.to_string();
    let decks = meta.decks.to_string();
    let dconf = json!({"1": {"id": 1, "name": "Default"}}).to_string();
    let tags = json!({}).to_string();
    connection
        .execute(
            "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
             VALUES (1, 0, 0, 0, 11, 0, 0, 0, ?, ?, ?, ?, ?)",
            params![conf, models, decks, dconf, tags],
        )
        .unwrap();
    let transaction = connection.transaction().unwrap();

    for note in &seed.notes {
        let sort_field = note.fields.split('\u{001f}').next().unwrap_or("");
        transaction
            .execute(
                "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
                 VALUES (?, ?, ?, 0, 0, '', ?, ?, 0, 0, '')",
                params![note.id, note.guid, note.mid, note.fields, sort_field],
            )
            .unwrap();
    }
    for card in &seed.cards {
        transaction
            .execute(
                "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor,
                     reps, lapses, left, odue, odid, flags, data)
                 VALUES (?, ?, ?, ?, 0, 0, 0, 0, 1, 0, 2500, 0, 0, 0, 0, 0, 0, '')",
                params![card.id, card.note_id, card.deck_id, card.ordinal],
            )
            .unwrap();
    }
    if seed.revlog {
        transaction
            .execute(
                "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type)
                 VALUES (1000, 100, 0, 3, 1, 0, 2500, 1200, 0)",
                [],
            )
            .unwrap();
    }
    transaction.commit().unwrap();
}

fn count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn strings(connection: &Connection, sql: &str) -> Vec<String> {
    let mut statement = connection.prepare(sql).unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|value| value.unwrap())
        .collect()
}

fn query_string(connection: &Connection, sql: &str, value: &str) -> String {
    connection
        .query_row(sql, params![value], |row| row.get(0))
        .unwrap()
}

fn query_id(connection: &Connection, sql: &str, value: &str) -> i64 {
    connection
        .query_row(sql, params![value], |row| row.get(0))
        .unwrap()
}

fn build_zip(path: &Path, entries: &[(&str, Vec<u8>)]) {
    let file = File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

fn unix_seconds() -> i64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(elapsed.as_secs()).unwrap()
}

fn write_review_source(path: &Path, crt: i64, due: i64) {
    let seed = Seed {
        notes: vec![TestNote {
            id: 1,
            guid: "review-guid".to_owned(),
            mid: 1,
            fields: "question\u{001f}answer".to_owned(),
        }],
        cards: vec![TestCard {
            id: 100,
            note_id: 1,
            deck_id: 1,
            ordinal: 0,
        }],
        revlog: false,
    };
    write_collection(path, &seed);
    let connection = Connection::open(path).unwrap();
    connection
        .execute("UPDATE col SET crt = ?1 WHERE id = 1", [crt])
        .unwrap();
    connection
        .execute(
            "UPDATE cards SET type = 2, queue = 2, ivl = 10, due = ?1 WHERE id = 100",
            [due],
        )
        .unwrap();
}

#[test]
fn fresh_import_preserves_source_crt_and_due_scale() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.anki2");
    let now = unix_seconds();
    let source_days = 20_i64;
    let source_crt = now.saturating_sub(DAY_SECS.saturating_mul(source_days));
    let source_due = source_days.saturating_add(5);
    write_review_source(&source, source_crt, source_due);

    let package = dir.path().join("review.apkg");
    export_apkg(&source, &dir.path().join("media"), &package).unwrap();
    let collection = dir.path().join("fresh.anki2");
    import_apkg(&package, &collection, &dir.path().join("fresh-media"))
        .unwrap();

    let connection = Connection::open(&collection).unwrap();
    let stored_crt: i64 = connection
        .query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored_crt, source_crt);
    drop(connection);

    let store = AnkiCollection::open(&collection).unwrap();
    let due = store.due_cards(DueCardsQuery::all(10), now).unwrap();
    assert_eq!(due.as_slice(), &[]);
    let card = store.card(100).unwrap().unwrap();
    assert_eq!(card.due, source_due);
}

#[test]
fn colpkg_roundtrip_preserves_notes_cards_and_media() {
    let fixture = Fixture::new();
    fs::write(fixture.media.join("photo.png"), b"image").unwrap();
    let package = fixture.dir.path().join("backup.colpkg");
    export_colpkg(&fixture.source, &fixture.media, &package).unwrap();

    let destination = fixture.dir.path().join("restored");
    let collection = import_colpkg(&package, &destination).unwrap();
    let connection = Connection::open(collection).unwrap();
    assert_eq!(count(&connection, "notes"), 2);
    assert_eq!(count(&connection, "cards"), 2);
    assert_eq!(count(&connection, "revlog"), 1);
    let guids = strings(&connection, "SELECT guid FROM notes ORDER BY guid");
    assert_eq!(guids, vec!["guid-a", "guid-b"]);
    assert_eq!(
        fs::read(destination.join("media/photo.png")).unwrap(),
        b"image".to_vec()
    );
    {
        let fixture = Fixture::new();
        fs::write(fixture.media.join("photo.png"), b"new").unwrap();
        let package = fixture.package();
        let collection = fixture.dir.path().join("collision.anki2");
        let media = fixture.dir.path().join("collision-media");
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("photo.png"), b"old").unwrap();
        import_apkg(&package, &collection, &media).unwrap();
        assert_eq!(fs::read(media.join("photo.png")).unwrap(), b"old".to_vec());
        let hashed = media
            .read_dir()
            .unwrap()
            .map(|entry| {
                entry.unwrap().file_name().to_string_lossy().into_owned()
            })
            .find(|name| {
                name.starts_with("photo-")
                    && Path::new(name).extension().and_then(|ext| ext.to_str())
                        == Some("png")
            })
            .expect("conflicting media gets a hash suffix");
        assert_eq!(fs::read(media.join(&hashed)).unwrap(), b"new".to_vec());
        let connection = Connection::open(collection).unwrap();
        let fields = query_string(
            &connection,
            "SELECT flds FROM notes WHERE guid = ?",
            "guid-a",
        );
        assert!(fields.contains(&hashed));
    }
}

const PACKAGE_MODEL_ID: i64 = 500;
const PACKAGE_DECK_ID: i64 = 700;

fn merge_package(directory: &Path, meta: &SourceMeta, seed: &Seed) -> PathBuf {
    let collection = directory.join("merge-source.anki2");
    write_collection_with(&collection, seed, meta);
    let package = directory.join("merge.apkg");
    build_zip(
        &package,
        &[("collection.anki2", fs::read(&collection).unwrap())],
    );
    package
}

fn model_json(id: i64, name: &str, fields: &[&str]) -> Value {
    let entries = fields
        .iter()
        .enumerate()
        .map(|(ord, field)| json!({"name": field, "ord": ord}))
        .collect::<Vec<_>>();
    json!({
        "id": id,
        "name": name,
        "type": 0,
        "mod": 0,
        "usn": 0,
        "sortf": 0,
        "did": 1,
        "flds": entries,
        "tmpls": [{"name": "Card 1", "ord": 0, "qfmt": "{{Front}}", "afmt": "{{FrontSide}}"}],
        "css": "",
        "latexPre": "",
        "latexPost": "",
        "req": []
    })
}

fn deck_json(id: i64, name: &str) -> Value {
    json!({"id": id, "name": name, "conf": 1, "desc": "", "dyn": 0, "usn": 0})
}

fn entry_map(entries: &[Value]) -> Value {
    let mut map = serde_json::Map::new();
    for entry in entries {
        let id = entry.get("id").and_then(Value::as_i64).unwrap();
        let _ = map.insert(id.to_string(), entry.clone());
    }
    Value::Object(map)
}

fn col_column(connection: &Connection, column: &str) -> Value {
    let sql = format!("SELECT {column} FROM col WHERE id = 1");
    let text: String =
        connection.query_row(&sql, [], |row| row.get(0)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn entry_names(value: &Value) -> Vec<String> {
    let mut names = value
        .as_object()
        .unwrap()
        .values()
        .map(|entry| {
            entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn entry_ids(value: &Value, name: &str) -> Vec<i64> {
    let mut ids = value
        .as_object()
        .unwrap()
        .values()
        .filter(|entry| entry.get("name").and_then(Value::as_str) == Some(name))
        .map(|entry| entry.get("id").and_then(Value::as_i64).unwrap())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

fn import_into(
    directory: &Path,
    package: &Path,
    collection: &Path,
) -> Connection {
    import_apkg(package, collection, &directory.join("import-media")).unwrap();
    let connection = Connection::open(collection).unwrap();
    ranki_storage::register_collations(&connection).unwrap();
    connection
}

#[test]
fn subdeck_merge_keeps_hierarchy() {
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("existing.anki2");
    write_collection_with(
        &destination,
        &Seed {
            notes: vec![],
            cards: vec![],
            revlog: false,
        },
        &SourceMeta {
            models: entry_map(&[model_json(11, "Basic", &["Front", "Back"])]),
            decks: entry_map(&[deck_json(12, "Parent")]),
        },
    );
    let meta = SourceMeta {
        models: entry_map(&[model_json(
            PACKAGE_MODEL_ID,
            "Basic",
            &["Front", "Back"],
        )]),
        decks: entry_map(&[
            deck_json(PACKAGE_DECK_ID, "Default"),
            deck_json(701, "Parent"),
            deck_json(702, "Parent::Child"),
        ]),
    };
    let seed = Seed {
        notes: vec![
            TestNote {
                id: 10,
                guid: "parent".to_owned(),
                mid: PACKAGE_MODEL_ID,
                fields: "a\u{001f}b".to_owned(),
            },
            TestNote {
                id: 11,
                guid: "child".to_owned(),
                mid: PACKAGE_MODEL_ID,
                fields: "c\u{001f}d".to_owned(),
            },
        ],
        cards: vec![
            TestCard {
                id: 20,
                note_id: 10,
                deck_id: 701,
                ordinal: 0,
            },
            TestCard {
                id: 21,
                note_id: 11,
                deck_id: 702,
                ordinal: 0,
            },
        ],
        revlog: false,
    };
    let package = merge_package(dir.path(), &meta, &seed);

    let connection = import_into(dir.path(), &package, &destination);

    let decks = col_column(&connection, "decks");
    assert_eq!(
        entry_names(&decks),
        [
            "Default".to_owned(),
            "Parent".to_owned(),
            "Parent::Child".to_owned()
        ]
    );
    assert_eq!(entry_ids(&decks, "Parent"), [12]);
    let child_id = entry_ids(&decks, "Parent::Child").first().copied().unwrap();
    assert_eq!(
        query_id(&connection, "SELECT did FROM cards WHERE nid = ?", "10"),
        12
    );
    assert_eq!(
        query_id(&connection, "SELECT did FROM cards WHERE nid = ?", "11"),
        child_id
    );
}

#[test]
fn import_rejects_a_note_whose_model_is_not_in_the_package() {
    let fixture = Fixture::new();
    write_collection_with(
        &fixture.source,
        &Seed {
            notes: vec![TestNote {
                id: 1,
                guid: "orphan-model".to_owned(),
                mid: 999,
                fields: "front\u{001f}back".to_owned(),
            }],
            cards: vec![TestCard {
                id: 100,
                note_id: 1,
                deck_id: 1,
                ordinal: 0,
            }],
            revlog: false,
        },
        &SourceMeta::fixture(),
    );
    let package = fixture.package();
    let collection = fixture.dir.path().join("target.anki2");
    let media = fixture.dir.path().join("target-media");
    assert!(
        import_apkg(&package, &collection, &media).is_err(),
        "a note must not land on a model the package does not carry"
    );
}
