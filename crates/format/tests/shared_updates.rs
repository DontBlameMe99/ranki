#![expect(
    clippy::assert_is_empty,
    clippy::too_many_arguments,
    clippy::unwrap_used,
    reason = "test fixtures use fixed identifiers and explicit SQL"
)]

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

use ranki_format::ImportOptions;
use ranki_format::import_apkg_with_options;
use ranki_format::shared;
use ranki_format::shared::LinkedSource;
use ranki_format::shared::UpdateSummary;
use rusqlite::Connection;
use rusqlite::params;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const SCHEMA11: &str = "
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

struct Fixture {
    dir: TempDir,
    media: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        fs::create_dir_all(&media).unwrap();
        Self { dir, media }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(format!("{name}.anki2"))
    }

    /// Writes a one-deck, one-note source collection the tests package.
    fn source(&self, name: &str, text: &str, modified: i64) -> PathBuf {
        let path = self.path(name);
        let _ = fs::remove_file(&path);
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(SCHEMA11).unwrap();
        connection
            .execute(
                "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
                 VALUES (1, 0, 10, 999, 11, 0, 3, 0, ?1, ?2, ?3, ?4, '{}')",
                params![
                    json!({"activeDecks": [1], "curDeck": 1, "curModel": 1}).to_string(),
                    entries(&[model()]).to_string(),
                    entries(&[deck()]).to_string(),
                    entries(&[preset()]).to_string(),
                ],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
                 VALUES (1, 'shared', 1, ?1, 0, '', ?2, ?2, 0, 0, '')",
                params![modified, text],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl,
                                    factor, reps, lapses, left, odue, odid, flags, data)
                 VALUES (11, 1, 1, 0, 0, 0, 0, 0, 1, 0, 2500, 0, 0, 0, 0, 0, 0, '')",
                [],
            )
            .unwrap();
        path
    }

    fn package(&self, collection: &Path, name: &str) -> PathBuf {
        self.wrap(collection, name, &[])
    }

    fn wrap(&self, collection: &Path, name: &str, markers: &[&str]) -> PathBuf {
        let package = self.dir.path().join(format!("{name}.apkg"));
        let file = fs::File::create(&package).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file("collection.anki2", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&fs::read(collection).unwrap()).unwrap();
        writer
            .start_file("media", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"{}").unwrap();
        for marker in markers {
            writer
                .start_file(*marker, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"").unwrap();
        }
        writer.finish().unwrap();
        package
    }

    fn import(&self, package: &Path, name: &str) -> PathBuf {
        let collection = self.path(name);
        import_apkg_with_options(
            package,
            &collection,
            &self.media,
            ImportOptions::default(),
        )
        .unwrap();
        collection
    }
}

fn model() -> Value {
    json!({
        "id": 1,
        "name": "Basic",
        "type": 0,
        "mod": 0,
        "usn": 0,
        "sortf": 0,
        "did": 1,
        "flds": [{"name": "Front", "ord": 0}],
        "tmpls": [{"name": "Card 1", "ord": 0, "qfmt": "{{Front}}", "afmt": "{{Front}}", "did": null}],
        "css": "",
        "req": [],
    })
}

fn deck() -> Value {
    json!({"id": 1, "name": "Default", "conf": 1, "desc": "", "dyn": 0, "usn": 0, "mod": 0})
}

fn preset() -> Value {
    let mut config = ranki_storage::schema11_default_deck_config(0);
    let object = config.as_object_mut().unwrap();
    let _ = object.insert("id".into(), json!(1));
    let _ = object.insert("name".into(), json!("Default"));
    config
}

fn entries(values: &[Value]) -> Value {
    let mut map = serde_json::Map::new();
    for value in values {
        let id = value.get("id").and_then(Value::as_i64).unwrap();
        let _ = map.insert(id.to_string(), value.clone());
    }
    Value::Object(map)
}

fn field(connection: &Connection, sql: &str) -> String {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn number(connection: &Connection, sql: &str) -> i64 {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// Puts a card in a reviewed state, as if the user had studied it.
fn study(collection: &Path) {
    let connection = Connection::open(collection).unwrap();
    connection
        .execute(
            "UPDATE cards SET type = 2, queue = 2, due = 100, ivl = 30,
                              factor = 2500, reps = 5, lapses = 1",
            [],
        )
        .unwrap();
}

fn card(collection: &Path, column: &str) -> i64 {
    let connection = Connection::open(collection).unwrap();
    let sql = format!("SELECT {column} FROM cards");
    number(&connection, &sql)
}

fn note_text(collection: &Path) -> String {
    let connection = Connection::open(collection).unwrap();
    field(&connection, "SELECT flds FROM notes WHERE guid = 'shared'")
}

#[test]
fn a_changed_package_updates_notes_and_keeps_review_state() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "shared");
    let collection = fixture.import(&package, "target");
    study(&collection);
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");

    let recorded = shared::load_links(&collection).unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, fs::canonicalize(&package).unwrap());
    assert!(!shared::is_pending(&recorded[0]));

    // The author published a newer copy of the same deck at the same path.
    let newer = fixture.source("source", "a longer new text", 900);
    let _package = fixture.package(&newer, "shared");
    let recorded = shared::load_links(&collection).unwrap();
    assert!(shared::is_pending(&recorded[0]));

    let summary = shared::update_linked(&collection, &fixture.media).unwrap();
    assert_eq!(summary.updated.len(), 1);
    assert_eq!(summary.notes(), 1);
    assert_eq!(summary.dropped, 0);
    assert!(summary.skipped.is_empty());
    assert_eq!(note_text(&collection), "a longer new text");
    assert_eq!(note_text(&collection).len(), "a longer new text".len());

    // Text followed the package. The studied card kept its own schedule, and
    // the update added no second card.
    assert_eq!(card(&collection, "reps"), 5);
    assert_eq!(card(&collection, "ivl"), 30);
    assert_eq!(card(&collection, "due"), 100);
    assert_eq!(card(&collection, "type"), 2);
    assert_eq!(
        number(
            &Connection::open(&collection).unwrap(),
            "SELECT COUNT(*) FROM cards"
        ),
        1
    );

    // One pass per file state: the second run has nothing left to do.
    let again = shared::update_linked(&collection, &fixture.media).unwrap();
    assert_eq!(again, UpdateSummary::default());
}

#[test]
fn local_edits_newer_than_the_package_survive_an_update() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "shared");
    let collection = fixture.import(&package, "target");
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");

    // The user edited the note after the import, so the local copy is newer.
    let connection = Connection::open(&collection).unwrap();
    connection
        .execute(
            "UPDATE notes SET flds = 'mine', mod = 5000 WHERE guid = 'shared'",
            [],
        )
        .unwrap();
    drop(connection);

    let newer = fixture.source("source", "a longer new text", 900);
    let _package = fixture.package(&newer, "shared");
    let summary = shared::update_linked(&collection, &fixture.media).unwrap();

    assert_eq!(summary.updated.len(), 1);
    assert_eq!(summary.updated[0].report.note_outcomes.duplicate, 1);
    assert_eq!(note_text(&collection), "mine");
}

#[test]
fn a_package_that_disappeared_is_dropped() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "shared");
    let collection = fixture.import(&package, "target");
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");

    fs::remove_file(&package).unwrap();
    let summary = shared::update_linked(&collection, &fixture.media).unwrap();

    assert_eq!(summary.dropped, 1);
    assert!(summary.updated.is_empty());
    assert!(shared::load_links(&collection).unwrap().is_empty());
    assert!(!shared::links_path(&collection).is_file());
}

#[test]
fn a_collection_package_is_never_applied_as_an_update() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "restore");
    let collection = fixture.import(&package, "target");
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");

    let newer = fixture.source("source", "a longer new text", 900);
    let restore = fixture.wrap(&newer, "restore", &[".ranki-colpkg"]);
    let recorded: Vec<LinkedSource> = shared::load_links(&collection).unwrap();
    assert_eq!(recorded.len(), 1);
    let summary = shared::update_linked(&collection, &fixture.media).unwrap();

    assert!(summary.updated.is_empty());
    assert_eq!(summary.skipped.len(), 1);
    assert_eq!(summary.skipped[0].path, fs::canonicalize(&restore).unwrap());
    assert_eq!(note_text(&collection), "old");
}

#[test]
fn a_package_that_cannot_be_applied_stays_pending() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "shared");
    let collection = fixture.import(&package, "target");
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");

    // A half-finished download is not a package, so the merge fails.
    fs::write(&package, b"not a package yet").unwrap();
    let broken = shared::update_linked(&collection, &fixture.media).unwrap();
    assert!(broken.updated.is_empty());
    assert_eq!(broken.skipped.len(), 1);
    let recorded = shared::load_links(&collection).unwrap();
    assert!(
        shared::is_pending(&recorded[0]),
        "a failed package must stay pending"
    );

    // Once the download completes, the same link applies.
    let newer = fixture.source("source", "a longer new text", 900);
    let _package = fixture.package(&newer, "shared");
    let summary = shared::update_linked(&collection, &fixture.media).unwrap();
    assert_eq!(summary.updated.len(), 1);
    assert_eq!(note_text(&collection), "a longer new text");
}

#[test]
fn a_skipped_collection_package_is_reported_once() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "restore");
    let collection = fixture.import(&package, "target");
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");

    let newer = fixture.source("source", "a longer new text", 900);
    let _restore = fixture.wrap(&newer, "restore", &[".ranki-colpkg"]);
    let first = shared::update_linked(&collection, &fixture.media).unwrap();
    assert_eq!(first.skipped.len(), 1);
    let again = shared::update_linked(&collection, &fixture.media).unwrap();
    assert_eq!(again, UpdateSummary::default());
}

#[test]
fn forgetting_links_stops_the_updates() {
    let fixture = Fixture::new();
    let source = fixture.source("source", "old", 100);
    let package = fixture.package(&source, "shared");
    let collection = fixture.import(&package, "target");
    shared::record_link(
        &collection,
        &package,
        shared::package_state(&package).unwrap(),
    )
    .expect("record the import");
    shared::forget_links(&collection).expect("forget the links");

    assert!(shared::load_links(&collection).unwrap().is_empty());
    let newer = fixture.source("source", "a longer new text", 900);
    let _package = fixture.package(&newer, "shared");
    let summary = shared::update_linked(&collection, &fixture.media).unwrap();
    assert_eq!(summary, UpdateSummary::default());
    assert_eq!(note_text(&collection), "old");
}
