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
use ranki_storage::Collection;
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
fn introduced_today_uses_the_collection_day_number() {
    let (_directory, mut collection, deck) = seeded();
    let now = now_secs();
    let collection_today =
        i64::from(collection.timing(now).expect("timing").days_elapsed);
    let mut studied = collection
        .effective_decks()
        .expect("decks")
        .into_iter()
        .find(|item| item.id == deck)
        .expect("deck");
    studied.common.last_day_studied =
        u32::try_from(collection_today).expect("day fits u32");
    studied.common.new_studied = 10;
    collection.write_deck(&studied).expect("write deck");

    let plan = plan(deck, 14);
    collection.write_exam_plan(&plan).expect("write plan");
    let status = collection.exam_preview(&plan, now).expect("preview");
    // Four unseen cards plus ten introduced today over eleven learning days
    // pace at two per day. Reading zero introduced cards paces at one.
    assert_eq!(status.projection.applied, 2);
}

#[test]
fn projection_uses_the_deck_retention_override() {
    let (_directory, mut collection, deck) = seeded();
    let now = now_secs();
    let plan = plan(deck, 14);
    collection.write_exam_plan(&plan).expect("write plan");
    let at_preset = collection
        .exam_preview(&plan, now)
        .expect("preview")
        .projection;
    let mut changed = collection
        .effective_decks()
        .expect("decks")
        .into_iter()
        .find(|item| item.id == deck)
        .expect("deck");
    changed.overrides.desired_retention = Some(0.99);
    collection.write_deck(&changed).expect("write deck");
    let overridden = collection
        .exam_preview(&plan, now)
        .expect("preview")
        .projection;
    let reviews = |projection: &ranki_model::Projection| {
        projection.rows.iter().map(|row| row.reviews).sum::<u32>()
    };
    assert_ne!(reviews(&at_preset), reviews(&overridden));
}
