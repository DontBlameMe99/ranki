#![expect(
    clippy::missing_const_for_fn,
    clippy::needless_borrows_for_generic_args,
    clippy::needless_pass_by_value,
    clippy::too_many_arguments,
    clippy::unwrap_used,
    reason = "test fixtures use fixed identifiers and explicit SQL"
)]

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::slice;

use ranki_format::CollectionFiles;
use ranki_format::ImportOptions;
use ranki_format::UpdateCondition;
use ranki_model::NoteModel;
use ranki_model::stock::NORMAL_CSS;
use ranki_model::stock::STOCK_LATEX_POST;
use ranki_model::stock::STOCK_LATEX_PRE;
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

const SCHEMA18_TABLES: &str = "
CREATE TABLE decks (
    id INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL COLLATE unicase,
    mtime_secs INTEGER NOT NULL, usn INTEGER NOT NULL,
    common BLOB NOT NULL, kind BLOB NOT NULL
);
CREATE UNIQUE INDEX idx_decks_name ON decks (name);
CREATE TABLE deck_config (
    id INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL COLLATE unicase,
    mtime_secs INTEGER NOT NULL, usn INTEGER NOT NULL, config BLOB NOT NULL
);
CREATE TABLE tags (
    tag TEXT PRIMARY KEY COLLATE unicase, usn INTEGER NOT NULL, collapsed INTEGER NOT NULL
);
CREATE TABLE notetypes (
    id INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL COLLATE unicase,
    mtime_secs INTEGER NOT NULL, usn INTEGER NOT NULL, config BLOB NOT NULL
);
CREATE UNIQUE INDEX idx_notetypes_name ON notetypes (name);
CREATE TABLE fields (
    ntid INTEGER NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL,
    config BLOB NOT NULL, PRIMARY KEY (ntid, ord)
) WITHOUT ROWID;
CREATE TABLE templates (
    ntid INTEGER NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL,
    mtime_secs INTEGER NOT NULL, usn INTEGER NOT NULL, config BLOB NOT NULL,
    PRIMARY KEY (ntid, ord)
) WITHOUT ROWID;
";

#[derive(Clone)]
struct Note {
    id: i64,
    guid: &'static str,
    mid: i64,
    modified: i64,
    fields: &'static str,
    tags: &'static str,
}

#[derive(Clone, Copy)]
struct Card {
    id: i64,
    nid: i64,
    did: i64,
    ord: i64,
}

#[derive(Clone, Copy)]
struct Review {
    id: i64,
    cid: i64,
}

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

    fn collection11(
        &self,
        name: &str,
        models: Value,
        decks: Value,
        presets: Value,
        notes: &[Note],
        cards: &[Card],
        reviews: &[Review],
    ) -> PathBuf {
        let path = self.path(name);
        let _ = fs::remove_file(&path);
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(SCHEMA11).unwrap();
        connection
            .execute(
                "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
                 VALUES (1, 0, 10, 999, 11, 0, 3, 0, ?1, ?2, ?3, ?4, ?5)",
                params![
                    json!({"activeDecks": [1], "curDeck": 1, "curModel": 1}).to_string(),
                    models.to_string(),
                    decks.to_string(),
                    presets.to_string(),
                    json!({}).to_string(),
                ],
            )
            .unwrap();
        write_records(&connection, notes, cards, reviews);
        path
    }

    fn collection18(
        &self,
        name: &str,
        preset: &ranki_model::DeckPreset,
        deck: &ranki_model::EffectiveDeck,
        model: &NoteModel,
        notes: &[Note],
        cards: &[Card],
    ) -> PathBuf {
        let path = self.path(name);
        let _ = fs::remove_file(&path);
        let connection = Connection::open(&path).unwrap();
        ranki_storage::register_collations(&connection).unwrap();
        connection.execute_batch(SCHEMA11).unwrap();
        connection.execute_batch(SCHEMA18_TABLES).unwrap();
        connection
            .execute(
                "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
                 VALUES (1, 0, 10, 999, 18, 0, 3, 0, '{}', '', '', '', '{}')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO deck_config (id, name, mtime_secs, usn, config) VALUES (?1, ?2, 0, 0, ?3)",
                params![
                    preset.id,
                    preset.name,
                    ranki_storage::preset_to_proto(preset),
                ],
            )
            .unwrap();
        let (common, kind) = ranki_storage::deck_to_proto(deck);
        connection
            .execute(
                "INSERT INTO decks (id, name, mtime_secs, usn, common, kind) VALUES (?1, ?2, 0, 0, ?3, ?4)",
                params![
                    deck.id,
                    ranki_storage::encode_deck_name(&deck.name),
                    common,
                    kind,
                ],
            )
            .unwrap();
        ranki_storage::insert_model_tables_for_import(
            &connection,
            model,
            ranki_storage::ImportStamp::new(0, 0),
        )
        .unwrap();
        write_records(&connection, notes, cards, &[]);
        path
    }

    fn package(&self, collection: &Path, name: &str) -> PathBuf {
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
        writer.finish().unwrap();
        package
    }

    fn import(
        &self,
        package: &Path,
        name: &str,
    ) -> (PathBuf, ranki_format::ImportReport) {
        self.import_with(package, name, ImportOptions::default())
    }

    fn import_with(
        &self,
        package: &Path,
        name: &str,
        options: ImportOptions,
    ) -> (PathBuf, ranki_format::ImportReport) {
        let collection = self.path(name);
        let target = CollectionFiles::new(&collection, &self.media);
        let report =
            ranki_format::import_apkg_with_options(options, package, &target)
                .unwrap();
        (collection, report)
    }
}

fn write_records(
    connection: &Connection,
    notes: &[Note],
    cards: &[Card],
    reviews: &[Review],
) {
    for note in notes {
        let sort_field =
            note.fields.split('\u{001f}').next().unwrap_or_default();
        connection
            .execute(
                "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, 0, 0, '')",
                params![
                    note.id,
                    note.guid,
                    note.mid,
                    note.modified,
                    note.tags,
                    note.fields,
                    sort_field,
                ],
            )
            .unwrap();
    }
    for card in cards {
        connection
            .execute(
                "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl,
                                    factor, reps, lapses, left, odue, odid, flags, data)
                 VALUES (?1, ?2, ?3, ?4, 0, 0, 0, 0, 1, 0, 2500, 0, 0, 0, 0, 0, 0, '')",
                params![card.id, card.nid, card.did, card.ord],
            )
            .unwrap();
    }
    for review in reviews {
        connection
            .execute(
                "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type)
                 VALUES (?1, ?2, 0, 3, 1, 1, 2500, 100, 0)",
                params![review.id, review.cid],
            )
            .unwrap();
    }
}

fn model(id: i64, name: &str, fields: &[&str]) -> Value {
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
        "tmpls": [{"name": "Card 1", "ord": 0, "qfmt": "{{Front}}", "afmt": "{{Back}}", "did": null}],
        "css": "",
        "req": [],
    })
}

fn customize_model(model: &mut Value, css: &str, modified: i64, answer: &str) {
    let object = model.as_object_mut().unwrap();
    let _ = object.insert("css".to_owned(), json!(css));
    let _ = object.insert("mod".to_owned(), json!(modified));
    let template = object
        .get_mut("tmpls")
        .and_then(Value::as_array_mut)
        .and_then(|templates| templates.first_mut())
        .and_then(Value::as_object_mut)
        .unwrap();
    let _ = template.insert("afmt".to_owned(), json!(answer));
}

fn deck(id: i64, name: &str, conf: i64) -> Value {
    json!({"id": id, "name": name, "conf": conf, "desc": "", "dyn": 0, "usn": 0, "mod": 0})
}

fn entries(values: &[Value]) -> Value {
    let mut map = serde_json::Map::new();
    for value in values {
        let id = value.get("id").and_then(Value::as_i64).unwrap();
        let _ = map.insert(id.to_string(), value.clone());
    }
    Value::Object(map)
}

fn preset(id: i64, name: &str, learning: &[f32]) -> Value {
    let mut config = ranki_storage::schema11_default_deck_config(0);
    let object = config.as_object_mut().unwrap();
    let _ = object.insert("id".into(), json!(id));
    let _ = object.insert("name".into(), json!(name));
    let new = object.get_mut("new").unwrap().as_object_mut().unwrap();
    let _ = new.insert(
        "delays".into(),
        json!(
            learning
                .iter()
                .map(|value| f64::from(*value))
                .collect::<Vec<_>>()
        ),
    );
    config
}

fn note(
    id: i64,
    guid: &'static str,
    mid: i64,
    modified: i64,
    fields: &'static str,
) -> Note {
    Note {
        id,
        guid,
        mid,
        modified,
        fields,
        tags: "",
    }
}

fn field(connection: &Connection, sql: &str) -> String {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn number(connection: &Connection, sql: &str) -> i64 {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn col_value(connection: &Connection, column: &str) -> Value {
    let sql = format!("SELECT {column} FROM col WHERE id = 1");
    let text: String =
        connection.query_row(&sql, [], |row| row.get(0)).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn guid_updates_follow_mtime_and_detect_conflicts() {
    let fixture = Fixture::new();
    let models = entries(&[
        model(1, "Basic", &["Front", "Back"]),
        model(2, "Other", &["Front"]),
    ]);
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let destination_notes = [
        note(1, "newer", 1, 100, "old\u{001f}back"),
        note(2, "older", 1, 100, "old\u{001f}back"),
        note(3, "equal", 1, 100, "old\u{001f}back"),
        note(4, "conflict", 1, 100, "old\u{001f}back"),
    ];
    let destination = fixture.collection11(
        "mtime-dest",
        models.clone(),
        decks.clone(),
        presets.clone(),
        &destination_notes,
        &[],
        &[],
    );
    let source = fixture.collection11(
        "mtime-source",
        models,
        decks,
        presets,
        &[
            note(11, "newer", 1, 200, "new\u{001f}back"),
            note(12, "older", 1, 50, "stale\u{001f}back"),
            note(13, "equal", 1, 100, "same\u{001f}back"),
            note(14, "conflict", 2, 200, "conflict"),
        ],
        &[],
        &[],
    );
    {
        let source_connection = Connection::open(&source).unwrap();
        source_connection
            .execute(
                "UPDATE notes SET flags = 7, data = 'payload' WHERE guid = 'newer'",
                [],
            )
            .unwrap();
        let destination_connection = Connection::open(&destination).unwrap();
        destination_connection
            .execute(
                "UPDATE notes SET flags = 1, data = 'old' WHERE guid = 'newer'",
                [],
            )
            .unwrap();
    }
    let package = fixture.package(&source, "mtime");
    let (_, report) = fixture.import(&package, "mtime-dest");

    assert_eq!(report.note_outcomes.updated, 1);
    assert_eq!(report.note_outcomes.duplicate, 2);
    assert_eq!(report.note_outcomes.conflicting, 1);
    let connection = Connection::open(fixture.path("mtime-dest")).unwrap();
    assert_eq!(
        field(&connection, "SELECT flds FROM notes WHERE guid = 'newer'"),
        "new\u{001f}back"
    );
    assert_eq!(
        number(&connection, "SELECT mod FROM notes WHERE guid = 'newer'"),
        200
    );
    assert_eq!(
        field(&connection, "SELECT flds FROM notes WHERE guid = 'older'"),
        "old\u{001f}back"
    );
    assert_eq!(
        field(
            &connection,
            "SELECT flds FROM notes WHERE guid = 'conflict'"
        ),
        "old\u{001f}back"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the originalId remap plus the cloze merge separation read as one import scenario"
)]
fn original_id_maps_note_type_and_remaps_fields() {
    let fixture = Fixture::new();
    let mut target = model(50, "Basic", &["Front", "Back"]);
    if let Some(object) = target.as_object_mut() {
        let _ = object.insert("sortf".to_owned(), json!(1));
    }
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    fixture.collection11(
        "original-dest",
        entries(slice::from_ref(&target)),
        decks.clone(),
        presets.clone(),
        &[note(1, "note", 50, 100, "one\u{001f}two")],
        &[],
        &[],
    );
    let mut source_model = model(1, "Renamed", &["Extra", "Front", "Back"]);
    let object = source_model.as_object_mut().unwrap();
    let _ = object.insert("originalId".into(), json!(50));
    let _ = object.insert("mod".into(), json!(200));
    let template = object
        .get_mut("tmpls")
        .and_then(Value::as_array_mut)
        .and_then(|templates| templates.first_mut())
        .and_then(Value::as_object_mut)
        .unwrap();
    let _ = template.insert("ord".to_owned(), json!(1));
    let source = fixture.collection11(
        "original-source",
        entries(&[source_model]),
        decks,
        presets,
        &[note(1, "note", 1, 200, "extra\u{001f}one\u{001f}two")],
        &[Card {
            id: 20,
            nid: 1,
            did: 1,
            ord: 1,
        }],
        &[],
    );
    let package = fixture.package(&source, "original");
    let (collection, report) = fixture.import_with(
        &package,
        "original-dest",
        ImportOptions {
            merge_notetypes: true,
            ..ImportOptions::default()
        },
    );

    assert_eq!(report.notetype_outcomes.updated, 1);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    let merged = models.get("50").unwrap();
    let fields = merged
        .get("flds")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.get("name").unwrap().as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(fields, ["Front", "Back", "Extra"]);
    assert_eq!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'note'"),
        50
    );
    assert_eq!(
        field(&connection, "SELECT flds FROM notes WHERE guid = 'note'"),
        "one\u{001f}two\u{001f}extra"
    );
    assert_eq!(
        field(&connection, "SELECT sfld FROM notes WHERE guid = 'note'"),
        "two"
    );
    assert_eq!(
        number(&connection, "SELECT ord FROM cards WHERE id = 20"),
        0
    );
    {
        let fixture = Fixture::new();
        let mut target = model(50, "Basic", &["Front"]);
        let mut source = model(50, "Basic", &["Front"]);
        if let Some(object) = source.as_object_mut() {
            let _ = object.insert("type".to_owned(), json!(1));
            let _ = object.insert("mod".to_owned(), json!(200));
        }
        if let Some(object) = target.as_object_mut() {
            let _ = object.insert("mod".to_owned(), json!(100));
        }
        let decks = entries(&[deck(1, "Default", 1)]);
        let presets = entries(&[preset(1, "Default", &[1.0])]);
        fixture.collection11(
            "cloze-dest",
            entries(slice::from_ref(&target)),
            decks.clone(),
            presets.clone(),
            &[],
            &[],
            &[],
        );
        let source_path = fixture.collection11(
            "cloze-source",
            entries(slice::from_ref(&source)),
            decks,
            presets,
            &[note(1, "cloze", 50, 200, "{{c1::Paris}}\u{001f}back")],
            &[],
            &[],
        );
        let package = fixture.package(&source_path, "cloze");
        let (collection, _) = fixture.import_with(
            &package,
            "cloze-dest",
            ImportOptions {
                merge_notetypes: true,
                ..ImportOptions::default()
            },
        );
        let connection = Connection::open(collection).unwrap();
        let models = col_value(&connection, "models");
        assert_eq!(models.as_object().unwrap().len(), 2);
        let mid =
            number(&connection, "SELECT mid FROM notes WHERE guid = 'cloze'");
        assert_eq!(
            models.get(&mid.to_string()).unwrap().get("type").unwrap(),
            1
        );
    }
}

#[test]
fn renamed_stock_basic_stays_separate() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    fixture.collection11(
        "renamed-basic-dest",
        entries(&[model(1, "Basic", &["Front", "Back"])]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let mut foreign = model(1_607_392_324_130, "Vocab", &["Front", "Back"]);
    let object = foreign.as_object_mut().unwrap();
    let _ = object.insert("originalStockKind".to_owned(), json!(1));
    let source = fixture.collection11(
        "renamed-basic-source",
        entries(&[foreign]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back",
        )],
        &[],
        &[],
    );
    let package = fixture.package(&source, "renamed-basic");
    let (collection, report) = fixture.import(&package, "renamed-basic-dest");
    assert_eq!(report.notetype_outcomes.new, 1);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 2);
    let names: Vec<&str> = models
        .as_object()
        .unwrap()
        .values()
        .filter_map(|model| model.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"Vocab"), "{names:?}");
    assert_ne!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        1
    );
}

#[test]
fn foreign_basic_skips_renamed_destination_clone() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let mut local = model(50, "Vocab", &["Front", "Back"]);
    let object = local.as_object_mut().unwrap();
    let _ = object.insert("originalStockKind".to_owned(), json!(1));
    fixture.collection11(
        "renamed-dest",
        entries(&[local]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let source = fixture.collection11(
        "renamed-source",
        entries(&[model(1_607_392_324_130, "Basic", &["Front", "Back"])]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back",
        )],
        &[],
        &[],
    );
    let package = fixture.package(&source, "renamed");
    let (collection, report) = fixture.import(&package, "renamed-dest");
    assert_eq!(report.notetype_outcomes.new, 1);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 2);
    let names: Vec<&str> = models
        .as_object()
        .unwrap()
        .values()
        .filter_map(|model| model.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"Basic"), "{names:?}");
    assert_ne!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        50
    );
}

#[test]
fn foreign_basic_merges_into_stock_basic() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    fixture.collection11(
        "stock-basic-dest",
        entries(&[model(1, "Basic", &["Front", "Back"])]),
        decks.clone(),
        presets.clone(),
        &[note(1, "mine", 1, 100, "mine\u{001f}back")],
        &[],
        &[],
    );
    let mut foreign = model(1_607_392_324_130, "Basic", &["Front", "Back"]);
    let object = foreign.as_object_mut().unwrap();
    let _ = object.insert("css".to_owned(), json!("sender css"));
    let template = object
        .get_mut("tmpls")
        .and_then(Value::as_array_mut)
        .and_then(|templates| templates.first_mut())
        .and_then(Value::as_object_mut)
        .unwrap();
    let _ = template
        .insert("afmt".to_owned(), json!("{{FrontSide}}\n\n{{Back}} sender"));
    let source = fixture.collection11(
        "stock-basic-source",
        entries(&[foreign]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back",
        )],
        &[Card {
            id: 20,
            nid: 11,
            did: 1,
            ord: 0,
        }],
        &[],
    );
    let package = fixture.package(&source, "stock-basic");
    let (collection, report) = fixture.import(&package, "stock-basic-dest");
    assert_eq!(report.notetype_outcomes.updated, 1);
    assert_eq!(report.notetype_outcomes.new, 0);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 1);
    let adopted = models.get("1").unwrap();
    assert_eq!(adopted.get("css").unwrap(), "sender css");
    assert_eq!(
        adopted
            .get("tmpls")
            .unwrap()
            .as_array()
            .unwrap()
            .first()
            .unwrap()
            .get("afmt")
            .unwrap(),
        "{{FrontSide}}\n\n{{Back}} sender"
    );
    assert_eq!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        1
    );
    assert_eq!(
        field(&connection, "SELECT flds FROM notes WHERE guid = 'theirs'"),
        "front\u{001f}back"
    );
}

#[test]
fn foreign_basic_with_extra_field_stays_separate() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    fixture.collection11(
        "extra-basic-dest",
        entries(&[model(1, "Basic", &["Front", "Back"])]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let source = fixture.collection11(
        "extra-basic-source",
        entries(&[model(
            1_607_392_324_130,
            "Basic",
            &["Front", "Back", "Extra"],
        )]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back\u{001f}extra",
        )],
        &[],
        &[],
    );
    let package = fixture.package(&source, "extra-basic");
    let (collection, report) = fixture.import(&package, "extra-basic-dest");
    assert_eq!(report.notetype_outcomes.new, 1);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 2);
    let names: Vec<&str> = models
        .as_object()
        .unwrap()
        .values()
        .filter_map(|model| model.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"Basic+"), "{names:?}");
    assert_ne!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        1
    );
}
#[test]
fn stock_basic_adopts_incoming_content_when_older() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let mut destination_model = model(1, "Basic", &["Front", "Back"]);
    customize_model(&mut destination_model, "dest css", 200, "{{Back}}");
    fixture.collection11(
        "adopt-dest",
        entries(&[destination_model]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let mut incoming = model(1_607_392_324_130, "Basic", &["Front", "Back"]);
    customize_model(
        &mut incoming,
        "sender css",
        100,
        "{{FrontSide}}\n\n{{Back}} sender",
    );
    let source = fixture.collection11(
        "adopt-source",
        entries(&[incoming]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back",
        )],
        &[],
        &[],
    );
    let package = fixture.package(&source, "adopt");
    let (collection, report) = fixture.import(&package, "adopt-dest");
    assert_eq!(report.notetype_outcomes.updated, 1);
    assert_eq!(report.notetype_outcomes.new, 0);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 1);
    let adopted = models.get("1").unwrap();
    assert_eq!(adopted.get("name").unwrap(), "Basic");
    assert_eq!(adopted.get("css").unwrap(), "sender css");
    let template = adopted
        .get("tmpls")
        .unwrap()
        .as_array()
        .unwrap()
        .first()
        .unwrap();
    assert_eq!(template.get("qfmt").unwrap(), "{{Front}}");
    assert_eq!(
        template.get("afmt").unwrap(),
        "{{FrontSide}}\n\n{{Back}} sender"
    );
    assert_eq!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        1
    );
    drop(connection);
    let (_, second) = fixture.import(&package, "adopt-dest");
    assert_eq!(second.notetype_outcomes.duplicate, 1);
    assert_eq!(second.notetype_outcomes.updated, 0);
    let connection = Connection::open(fixture.path("adopt-dest")).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 1);
}

#[test]
fn stock_basic_same_id_older_incoming_keeps_local_content() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let mut destination_model = model(1, "Basic", &["Front", "Back"]);
    customize_model(&mut destination_model, "dest css", 200, "{{Back}}");
    fixture.collection11(
        "same-id-dest",
        entries(&[destination_model]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let mut incoming = model(1, "Basic", &["Front", "Back"]);
    customize_model(
        &mut incoming,
        "sender css",
        100,
        "{{FrontSide}}\n\n{{Back}} sender",
    );
    let source = fixture.collection11(
        "same-id-source",
        entries(&[incoming]),
        decks,
        presets,
        &[note(11, "theirs", 1, 200, "front\u{001f}back")],
        &[],
        &[],
    );
    let package = fixture.package(&source, "same-id");
    let (collection, report) = fixture.import(&package, "same-id-dest");
    assert_eq!(report.notetype_outcomes.duplicate, 1);
    assert_eq!(report.notetype_outcomes.updated, 0);
    assert_eq!(report.notetype_outcomes.new, 0);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 1);
    let kept = models.get("1").unwrap();
    assert_eq!(kept.get("css").unwrap(), "dest css");
    assert_eq!(kept.get("mod").unwrap(), 200);
    assert_eq!(
        kept.get("tmpls")
            .unwrap()
            .as_array()
            .unwrap()
            .first()
            .unwrap()
            .get("afmt")
            .unwrap(),
        "{{Back}}"
    );
}

#[test]
fn stock_basic_same_id_older_incoming_keeps_local_latex() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let stock_basic = |modified: i64| {
        let mut entry = model(1, "Basic", &["Front", "Back"]);
        let object = entry.as_object_mut().unwrap();
        let _ = object.insert("mod".to_owned(), json!(modified));
        let _ = object.insert("css".to_owned(), json!(NORMAL_CSS));
        let _ = object.insert("originalStockKind".to_owned(), json!(1));
        let _ = object.insert("latexPre".to_owned(), json!(STOCK_LATEX_PRE));
        let _ = object.insert("latexPost".to_owned(), json!(STOCK_LATEX_POST));
        let template = object
            .get_mut("tmpls")
            .and_then(Value::as_array_mut)
            .and_then(|templates| templates.first_mut())
            .and_then(Value::as_object_mut)
            .unwrap();
        let _ = template.insert(
            "afmt".to_owned(),
            json!("{{FrontSide}}\n\n<hr id=answer>\n\n{{Back}}"),
        );
        entry
    };
    let mut destination_model = stock_basic(200);
    let _ = destination_model
        .as_object_mut()
        .unwrap()
        .insert("latexPre".to_owned(), json!("LOCAL PRE\n"));
    let _ = destination_model
        .as_object_mut()
        .unwrap()
        .insert("latexPost".to_owned(), json!("LOCAL POST"));
    fixture.collection11(
        "latex-dest",
        entries(&[destination_model]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let source = fixture.collection11(
        "latex-source",
        entries(&[stock_basic(100)]),
        decks,
        presets,
        &[note(11, "theirs", 1, 200, "front\u{001f}back")],
        &[],
        &[],
    );
    let package = fixture.package(&source, "latex");
    let (collection, report) = fixture.import(&package, "latex-dest");
    assert_eq!(report.notetype_outcomes.duplicate, 1);
    assert_eq!(report.notetype_outcomes.updated, 0);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    let kept = models.get("1").unwrap();
    assert_eq!(kept.get("latexPre").unwrap(), "LOCAL PRE\n");
    assert_eq!(kept.get("latexPost").unwrap(), "LOCAL POST");
    assert_eq!(kept.get("mod").unwrap(), 200);
}

#[test]
fn stock_basic_keeps_destination_content_when_update_never() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let mut destination_model = model(1, "Basic", &["Front", "Back"]);
    customize_model(&mut destination_model, "dest css", 200, "{{Back}}");
    fixture.collection11(
        "never-dest",
        entries(&[destination_model]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let mut incoming = model(1_607_392_324_130, "Basic", &["Front", "Back"]);
    customize_model(
        &mut incoming,
        "sender css",
        100,
        "{{FrontSide}}\n\n{{Back}} sender",
    );
    let source = fixture.collection11(
        "never-source",
        entries(&[incoming]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back",
        )],
        &[],
        &[],
    );
    let package = fixture.package(&source, "never");
    let (collection, report) = fixture.import_with(
        &package,
        "never-dest",
        ImportOptions {
            update_notetypes: UpdateCondition::Never,
            ..ImportOptions::default()
        },
    );
    assert_eq!(report.notetype_outcomes.duplicate, 1);
    assert_eq!(report.notetype_outcomes.updated, 0);
    assert_eq!(report.notetype_outcomes.new, 0);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 1);
    let kept = models.get("1").unwrap();
    assert_eq!(kept.get("css").unwrap(), "dest css");
    assert_eq!(
        kept.get("tmpls")
            .unwrap()
            .as_array()
            .unwrap()
            .first()
            .unwrap()
            .get("afmt")
            .unwrap(),
        "{{Back}}"
    );
    assert_eq!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        1
    );
}

#[test]
fn non_stock_same_id_older_incoming_keeps_local_content() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let mut destination_model = model(1, "Custom", &["Front", "Back"]);
    customize_model(&mut destination_model, "dest css", 200, "{{Back}}");
    fixture.collection11(
        "nonstock-dest",
        entries(&[destination_model]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let mut incoming = model(1, "Custom", &["Front", "Back"]);
    customize_model(
        &mut incoming,
        "sender css",
        100,
        "{{FrontSide}}\n\n{{Back}} sender",
    );
    let source = fixture.collection11(
        "nonstock-source",
        entries(&[incoming]),
        decks,
        presets,
        &[note(11, "theirs", 1, 200, "front\u{001f}back")],
        &[],
        &[],
    );
    let package = fixture.package(&source, "nonstock");
    let (collection, report) = fixture.import(&package, "nonstock-dest");
    assert_eq!(report.notetype_outcomes.duplicate, 1);
    assert_eq!(report.notetype_outcomes.updated, 0);
    assert_eq!(report.notetype_outcomes.new, 0);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 1);
    let kept = models.get("1").unwrap();
    assert_eq!(kept.get("css").unwrap(), "dest css");
}

#[test]
fn stock_basic_with_extra_field_clones_and_keeps_destination() {
    let fixture = Fixture::new();
    let decks = entries(&[deck(1, "Default", 1)]);
    let presets = entries(&[preset(1, "Default", &[1.0, 10.0])]);
    let mut destination_model = model(1, "Basic", &["Front", "Back"]);
    customize_model(&mut destination_model, "dest css", 200, "{{Back}}");
    fixture.collection11(
        "extra-field-dest",
        entries(&[destination_model]),
        decks.clone(),
        presets.clone(),
        &[],
        &[],
        &[],
    );
    let mut incoming =
        model(1_607_392_324_130, "Basic", &["Front", "Back", "Extra"]);
    customize_model(
        &mut incoming,
        "sender css",
        100,
        "{{FrontSide}}\n\n{{Back}} sender",
    );
    let source = fixture.collection11(
        "extra-field-source",
        entries(&[incoming]),
        decks,
        presets,
        &[note(
            11,
            "theirs",
            1_607_392_324_130,
            200,
            "front\u{001f}back\u{001f}extra",
        )],
        &[],
        &[],
    );
    let package = fixture.package(&source, "extra-field");
    let (collection, report) = fixture.import(&package, "extra-field-dest");
    assert_eq!(report.notetype_outcomes.new, 1);
    let connection = Connection::open(collection).unwrap();
    let models = col_value(&connection, "models");
    assert_eq!(models.as_object().unwrap().len(), 2);
    let destination = models.get("1").unwrap();
    assert_eq!(destination.get("name").unwrap(), "Basic");
    assert_eq!(destination.get("css").unwrap(), "dest css");
    let destination_fields: Vec<&str> = destination
        .get("flds")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.get("name").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(destination_fields, ["Front", "Back"]);
    let clone_id = models
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, model)| model.get("name").unwrap() == "Basic+")
        .map(|(id, _)| id.parse::<i64>().unwrap())
        .unwrap();
    let clone = models.get(&clone_id.to_string()).unwrap();
    assert_eq!(clone.get("css").unwrap(), "sender css");
    let clone_fields: Vec<&str> = clone
        .get("flds")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.get("name").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(clone_fields, ["Front", "Back", "Extra"]);
    assert_eq!(
        number(&connection, "SELECT mid FROM notes WHERE guid = 'theirs'"),
        clone_id
    );
}

#[test]
fn unknown_protobuf_fields_survive_schema_conversion() {
    let fixture = Fixture::new();
    let raw = vec![0xaa, 0xbb, 0xcc];
    let mut preset =
        ranki_storage::preset_from_json(700, &preset(700, "Fast", &[5.0]));
    preset.raw = raw.clone();
    let deck = ranki_storage::deck_from_json(
        700,
        &json!({"id": 700, "name": "Fast", "conf": 700, "dyn": 0}),
    );
    let mut model = ranki_storage::models_from_json(
        &entries(&[model(500, "Extra", &["Front", "Back"])][..]).to_string(),
    )
    .unwrap()
    .remove(0);
    model.raw_config = Some(raw.clone());
    let source =
        fixture.collection18("raw-source", &preset, &deck, &model, &[], &[]);
    let first = fixture.package(&source, "raw-first");
    let (legacy, _) = fixture.import(&first, "raw-legacy");
    let second = fixture.package(&legacy, "raw-second");
    let destination = fixture.empty_schema18("raw-normalized");
    let imported = fixture.import_with(
        &second,
        "raw-normalized",
        ImportOptions::default(),
    );
    assert_eq!(imported.0, destination);
    let connection = Connection::open(destination).unwrap();
    let config: Vec<u8> = connection
        .query_row("SELECT config FROM deck_config WHERE id = 700", [], |row| {
            row.get(0)
        })
        .unwrap();
    let decoded =
        ranki_storage::preset_from_proto(ranki_storage::StoredPreset {
            id: 700,
            name: "Fast".to_owned(),
            mtime_secs: 0,
            usn: 0,
            bytes: &config,
        });
    assert_eq!(decoded.raw, raw);
    let models =
        ranki_storage::models_from_tables_with_prefix(&connection, "main")
            .unwrap();
    let imported_model = models
        .iter()
        .find(|entry| entry.id == 500)
        .expect("imported note type");
    assert_eq!(imported_model.raw_config, Some(raw));
}

impl Fixture {
    fn empty_schema18(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        let _ = fs::remove_file(&path);
        let connection = Connection::open(&path).unwrap();
        ranki_storage::register_collations(&connection).unwrap();
        connection.execute_batch(SCHEMA11).unwrap();
        connection.execute_batch(SCHEMA18_TABLES).unwrap();
        connection
            .execute(
                "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
                 VALUES (1, 0, 10, 999, 18, 0, 3, 0, '{}', '', '', '', '')",
                [],
            )
            .unwrap();
        path
    }
}

#[test]
fn normalized_tag_rows_import_with_collapsed_and_usn() {
    let fixture = Fixture::new();
    let preset =
        ranki_storage::preset_from_json(700, &preset(700, "Fast", &[5.0]));
    let deck = ranki_storage::deck_from_json(
        700,
        &json!({"id": 700, "name": "Fast", "conf": 700, "dyn": 0}),
    );
    let model = ranki_storage::models_from_json(
        &entries(&[model(500, "Extra", &["Front", "Back"])][..]).to_string(),
    )
    .unwrap()
    .remove(0);
    let mut tagged = note(1, "tagged", 500, 200, "front\u{001f}back");
    tagged.tags = " verbs ";
    let source = fixture.collection18(
        "tags-source",
        &preset,
        &deck,
        &model,
        &[tagged],
        &[],
    );
    {
        let connection = Connection::open(&source).unwrap();
        ranki_storage::register_collations(&connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO tags VALUES ('verbs', 2, 1), ('unused-tag', 6, 1);",
            )
            .unwrap();
    }
    let package = fixture.package(&source, "tags");
    let _ = fixture.empty_schema18("tags-dest");
    let (collection, _) =
        fixture.import_with(&package, "tags-dest", ImportOptions::default());
    let connection = Connection::open(collection).unwrap();
    ranki_storage::register_collations(&connection).unwrap();
    let row = |tag: &str| -> (i64, i64) {
        connection
            .query_row(
                "SELECT usn, collapsed FROM tags WHERE tag = ?1",
                [tag],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    assert_eq!(
        row("verbs"),
        (4, 1),
        "the destination usn is 3, the import stamps 4, and the source collapsed flag still wins"
    );
    assert_eq!(row("unused-tag"), (6, 1));
}

#[test]
fn fast_import_recomputes_stale_note_derivations() {
    let fixture = Fixture::new();
    let source = fixture.path("stale-source.anki2");
    let mut store = ranki_storage::Collection::create(&source).unwrap();
    ranki_core::Store::add_note(
        &mut store,
        &ranki_model::NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        },
    )
    .unwrap();
    drop(store);
    {
        let connection = Connection::open(&source).unwrap();
        connection
            .execute("UPDATE notes SET csum = 987654, sfld = 'stale'", [])
            .unwrap();
    }
    let package = fixture.dir.path().join("stale.apkg");
    ranki_format::export_apkg(&source, &fixture.media, &package).unwrap();
    let (collection, report) = fixture.import(&package, "stale-dest");
    assert_eq!(report.notes, 1);
    let connection = Connection::open(&collection).unwrap();
    let (checksum, sort_field) =
        ranki_storage::checksum_and_sort_field("front");
    assert_eq!(
        field(&connection, "SELECT sfld FROM notes LIMIT 1"),
        sort_field
    );
    assert_eq!(
        number(&connection, "SELECT csum FROM notes LIMIT 1"),
        checksum
    );
}
