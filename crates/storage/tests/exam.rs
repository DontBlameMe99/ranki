#![expect(clippy::expect_used, reason = "test fixtures panic on failure")]
#![expect(
    clippy::excessive_nesting,
    reason = "the row dump walks queries, rows and columns"
)]
//! Exam plan storage: the config round trip, deck removal, the gather
//! override, and the proof that a plan leaves scheduling rows untouched.

use std::path::Path;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use ranki_model::ExamPlan;
use ranki_model::NewNote;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_model::StoreError;
use ranki_storage::Collection;
use ranki_storage::ReopeningCollection;
use rusqlite::Connection;
use tempfile::TempDir;

fn fixture() -> (TempDir, Collection) {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("collection.anki2");
    let collection = Collection::create(&path).expect("create");
    (directory, collection)
}

fn now_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs(),
    )
    .expect("seconds")
}

fn today() -> i64 {
    let stamp = chrono::DateTime::from_timestamp(now_secs(), 0).expect("stamp");
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    stamp
        .with_timezone(&chrono::Local)
        .date_naive()
        .signed_duration_since(epoch)
        .num_days()
}

fn plan(deck: i64, days: i64) -> ExamPlan {
    ExamPlan {
        deck,
        date: today().saturating_add(days),
        buffer_days: 3,
        review_cap: 200,
        created_at: now_secs(),
    }
}

fn seeded() -> (TempDir, Collection, i64) {
    let (directory, mut collection) = fixture();
    let model = collection
        .ensure_model(StockModelKind::Basic)
        .expect("model");
    let deck = collection.create_deck("Midterms").expect("deck");
    for index in 0..4 {
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec![
                format!("Question {index}?"),
                format!("Answer {index}!"),
            ],
            tags: Vec::new(),
        };
        collection.add_note(&note).expect("note");
    }
    (directory, collection, deck.id)
}

#[test]
fn a_plan_round_trips_through_collection_config() {
    let (_directory, mut collection, deck) = seeded();
    let stored = plan(deck, 24);
    collection.write_exam_plan(&stored).expect("write");

    let plans = collection.exam_plans().expect("plans");
    assert_eq!(plans, [stored]);

    let statuses = collection.exam_status(now_secs()).expect("status");
    assert_eq!(statuses.len(), 1);
    let status = statuses.first().expect("one plan");
    assert_eq!(status.plan, stored);
    assert_eq!(status.projection.unseen, 4);
    assert_eq!(status.projection.days_left, 24);

    assert!(collection.delete_exam_plan(deck).expect("delete"));
    assert_eq!(collection.exam_plans().expect("plans").len(), 0);
    assert!(!collection.delete_exam_plan(deck).expect("delete again"));
}

#[test]
fn invalid_plans_are_rejected() {
    let (_directory, mut collection, deck) = seeded();
    let mut past = plan(deck, 0);
    past.date = today();
    assert!(matches!(
        collection.write_exam_plan(&past),
        Err(StoreError::InvalidData(_))
    ));
    let mut buffered = plan(deck, 10);
    buffered.buffer_days = 15;
    assert!(matches!(
        collection.write_exam_plan(&buffered),
        Err(StoreError::InvalidData(_))
    ));
    let mut capped = plan(deck, 10);
    capped.review_cap = 1_000;
    assert!(matches!(
        collection.write_exam_plan(&capped),
        Err(StoreError::InvalidData(_))
    ));
    let missing = plan(deck + 999, 10);
    assert!(matches!(
        collection.write_exam_plan(&missing),
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(collection.exam_plans().expect("plans").len(), 0);
}

#[test]
fn a_malformed_plan_list_is_reported_not_wiped() {
    let (directory, collection, _deck) = seeded();
    let path = directory.path().join("collection.anki2");
    {
        let conn = Connection::open(&path).expect("open");
        let raw: String = conn
            .query_row("SELECT conf FROM col", [], |row| row.get(0))
            .expect("conf");
        let mut value: serde_json::Value =
            serde_json::from_str(&raw).expect("json");
        value
            .as_object_mut()
            .expect("object")
            .insert("ranki.exam_plans".to_owned(), serde_json::json!(7));
        conn.execute(
            "UPDATE col SET conf = ?1 WHERE id = 1",
            [value.to_string()],
        )
        .expect("write");
    }
    drop(collection);
    let reopened = Collection::open(&path).expect("reopen");
    assert!(matches!(
        reopened.exam_plans(),
        Err(StoreError::InvalidData(_))
    ));
}

#[test]
fn removing_a_deck_drops_its_plan() {
    let (_directory, mut collection, deck) = seeded();
    collection.write_exam_plan(&plan(deck, 20)).expect("write");
    collection.remove_deck(deck).expect("remove deck");
    assert_eq!(collection.exam_plans().expect("plans").len(), 0);
}

#[test]
fn a_plan_paces_the_gathered_new_limit() {
    let (_directory, mut collection, deck) = seeded();
    let now = now_secs();
    let before = collection
        .due_cards(Some(deck), 100, now)
        .expect("gather before");
    assert_eq!(before.len(), 4, "the deck limit holds without a plan");

    collection
        .write_exam_plan(&plan(deck, 120))
        .expect("write plan");
    let paced = collection
        .due_cards(Some(deck), 100, now)
        .expect("gather paced");
    assert_eq!(paced.len(), 1, "four cards over four months is one a day");

    assert!(collection.delete_exam_plan(deck).expect("delete plan"));
    let mut settings = collection
        .deck_settings(deck)
        .expect("settings")
        .expect("deck settings");
    settings.new_per_day = 3;
    collection
        .write_deck_settings(deck, &settings)
        .expect("write settings");
    collection
        .write_exam_plan(&plan(deck, 4))
        .expect("write plan");
    let held = collection
        .due_cards(Some(deck), 100, now)
        .expect("gather held");
    assert_eq!(held.len(), 3, "a lower deck limit keeps its own pace");
}

#[test]
fn a_plan_never_reaches_the_stored_preset() {
    let (_directory, mut collection, deck) = seeded();
    let before = collection
        .deck_settings(deck)
        .expect("settings")
        .expect("deck settings");
    collection
        .write_exam_plan(&plan(deck, 4))
        .expect("write plan");
    let now = now_secs();
    collection.due_cards(Some(deck), 100, now).expect("gather");
    let after = collection
        .deck_settings(deck)
        .expect("settings")
        .expect("deck settings");
    assert_eq!(before, after, "the plan is not a preset change");
}

fn rows(path: &Path) -> Vec<String> {
    let conn = Connection::open(path).expect("open");
    let mut dump = Vec::new();
    for query in [
        "SELECT id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, \
         reps, lapses, left, odue, odid, flags, data FROM cards ORDER BY id",
        "SELECT id, cid, usn, ease, ivl, lastIvl, factor, time, type FROM revlog \
         ORDER BY id",
        "SELECT decks FROM col ORDER BY id",
    ] {
        let mut statement = conn.prepare(query).expect("prepare");
        let columns = statement.column_count();
        let mut data = statement.query([]).expect("query");
        while let Some(row) = data.next().expect("row") {
            let mut values = Vec::new();
            for index in 0..columns {
                values
                    .push(format!("{:?}", row.get_ref(index).expect("column")));
            }
            dump.push(values.join("|"));
        }
    }
    dump
}

#[test]
fn the_reopening_store_forwards_exam_plans() {
    let (directory, collection, deck) = seeded();
    drop(collection);
    let mut store =
        ReopeningCollection::new(&directory.path().join("collection.anki2"));
    let stored = plan(deck, 12);
    store.write_exam_plan(&stored).expect("write");
    assert_eq!(store.exam_plans().expect("plans"), [stored]);
    assert_eq!(store.exam_status(now_secs()).expect("status").len(), 1);
    assert!(store.delete_exam_plan(deck).expect("delete"));
    assert_eq!(store.exam_plans().expect("plans").len(), 0);
}

#[test]
fn a_plan_leaves_scheduling_rows_byte_identical() {
    let (directory, mut collection, deck) = seeded();
    let path = directory.path().join("collection.anki2");
    let before = rows(&path);
    collection
        .write_exam_plan(&plan(deck, 14))
        .expect("write plan");
    assert_eq!(rows(&path), before, "a plan is invisible to cards");
    assert_eq!(collection.exam_plans().expect("plans").len(), 1);
    assert!(
        collection.due_cards(Some(deck), 100, now_secs()).is_ok(),
        "the plan does not break gathering"
    );
}

#[test]
fn a_malformed_config_row_is_an_error_and_never_overwritten() {
    let (directory, mut collection, deck) = seeded();
    let path = directory.path().join("collection.anki2");
    {
        let conn = Connection::open(&path).expect("open");
        conn.execute(
            "CREATE TABLE config (key TEXT PRIMARY KEY, val BLOB)",
            [],
        )
        .expect("config table");
        conn.execute(
            "INSERT INTO config (key, val) VALUES (?1, ?2)",
            rusqlite::params![
                ranki_model::EXAM_PLANS_KEY,
                b"{not json".as_slice()
            ],
        )
        .expect("corrupt the key");
    }
    let error = collection.exam_plans().expect_err("decode failure");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");
    assert!(
        collection.write_exam_plan(&plan(deck, 20)).is_err(),
        "a save must not replace what it could not read"
    );
    let conn = Connection::open(&path).expect("reopen");
    let stored: Vec<u8> = conn
        .query_row(
            "SELECT val FROM config WHERE key = ?1",
            [ranki_model::EXAM_PLANS_KEY],
            |row| row.get(0),
        )
        .expect("value survives");
    assert_eq!(stored, b"{not json");
}
