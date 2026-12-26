#![expect(clippy::expect_used, reason = "test setup panics on failure")]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::slice::from_ref;

use ranki_core::FsrsScheduler;
use ranki_core::ReviewAnswer;
use ranki_core::ReviewTime;
use ranki_core::Store;
use ranki_model::CardQueue;
use ranki_model::CardType;
use ranki_model::DueCardsQuery;
use ranki_model::NewNote;
use ranki_model::Rating;
use ranki_model::RevLog;
use ranki_model::RevLogKind;
use ranki_model::ReviewDecision;
use ranki_model::StockModelKind;
use ranki_model::StoreError;
use ranki_model::Timing;
use ranki_storage::Collection;
use rusqlite::Connection;
use rusqlite::OpenFlags;
use serde_json::Value;
use serde_json::json;
use sha1::Digest;
use sha1::Sha1;
use tempfile::TempDir;

fn fixture() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("collection.anki2");
    Collection::create(&path).expect("create");
    (directory, path)
}

fn read_only(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("read only")
}

fn file_hashes(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut hashes = BTreeMap::new();
    for item in fs::read_dir(directory).expect("read dir") {
        let entry = item.expect("entry");
        if entry.file_type().expect("file type").is_file() {
            let bytes = fs::read(entry.path()).expect("read file");
            let _ = hashes.insert(
                PathBuf::from(entry.file_name()),
                Sha1::digest(&bytes).to_vec(),
            );
        }
    }
    hashes
}

fn wal_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().expect("collection name").to_os_string();
    name.push("-wal");
    path.with_file_name(name)
}
fn now_secs(path: &Path) -> i64 {
    let conn = Connection::open(path).expect("open");
    conn.query_row("SELECT crt FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("created")
}

fn note(fields: &[&str], tags: &[&str]) -> NewNote {
    NewNote {
        model_id: 1,
        deck_id: 1,
        fields: fields.iter().map(|value| (*value).into()).collect(),
        tags: tags.iter().map(|value| (*value).into()).collect(),
    }
}

#[test]
fn due_queries_use_their_queue_indexes() {
    let (_directory, path) = fixture();
    let store = Collection::open(&path).expect("open");
    let _ = store
        .due_cards(DueCardsQuery::all(1), now_secs(&path))
        .expect("due");
    let conn = read_only(&path);
    let plan = |sql: &str, parameters: &[i64]| -> Vec<String> {
        conn.prepare(sql)
            .expect("prepare")
            .query_map(rusqlite::params_from_iter(parameters), |row| row.get(3))
            .expect("query")
            .map(|row| row.expect("row"))
            .collect()
    };
    let learning = plan(
        "EXPLAIN QUERY PLAN SELECT id FROM cards WHERE queue = ?1 AND due <= ?2 \
         ORDER BY due, id LIMIT ?3",
        &[1, i64::MAX, 20],
    );
    assert!(
        learning
            .iter()
            .any(|step| step.contains("idx_ranki_cards_queue_due")),
        "{learning:?}"
    );
    let new = plan(
        "EXPLAIN QUERY PLAN SELECT id FROM cards WHERE queue = ?1 \
         ORDER BY ord, due, id LIMIT ?2",
        &[0, 20],
    );
    assert!(
        new.iter()
            .any(|step| step.contains("idx_ranki_cards_queue_ord")),
        "{new:?}"
    );
    {
        let (_directory, path) = fixture();
        assert!(matches!(
            Collection::create(&path),
            Err(StoreError::InvalidData(_))
        ));
        let missing = path.with_file_name("missing.anki2");
        assert!(matches!(
            Collection::open(&missing),
            Err(StoreError::Backend(_))
        ));
    }
}

#[test]
fn undo_review_restores_card_and_deletes_log() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .add_note(&note(&["undo me", "answer"], &[]))
        .expect("add");
    let now = now_secs(&path);
    let before = store
        .due_cards(DueCardsQuery::all(1), now)
        .expect("due")
        .pop()
        .expect("due card");
    let timing = Timing::v1(now, store.collection_created().expect("created"));
    let decision = FsrsScheduler::default().schedule(
        &before,
        ReviewAnswer::new(Rating::Good, ReviewTime::at(timing)),
    );
    store.apply_review(&decision).expect("apply");
    assert_ne!(
        store.card(before.id).expect("card").expect("exists"),
        before
    );
    assert_eq!(store.review_history().expect("history").len(), 1);

    assert!(
        store
            .undo_review(&before, decision.revlog.id)
            .expect("undo")
    );
    let mut restored = store.card(before.id).expect("card").expect("exists");
    assert_eq!(restored.usn, -1, "local undo stays pending sync");
    restored.usn = before.usn;
    assert_eq!(restored, before);
    assert_eq!(
        store.review_history().expect("history"),
        [] as [ranki_model::RevLog; 0]
    );

    let unchanged = store.card(before.id).expect("card").expect("exists");
    assert!(
        !store
            .undo_review(&before, decision.revlog.id)
            .expect("retry")
    );
    assert_eq!(
        store.card(before.id).expect("card").expect("exists"),
        unchanged
    );
}

#[test]
fn stale_review_writes_are_rejected() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .add_note(&note(&["stale", "answer"], &[]))
        .expect("add");
    let now = now_secs(&path);
    let card = store
        .due_cards(DueCardsQuery::all(1), now)
        .expect("due")
        .pop()
        .expect("card");
    let timing = Timing::v1(now, store.collection_created().expect("created"));
    let decision = FsrsScheduler::default().schedule(
        &card,
        ReviewAnswer::new(Rating::Good, ReviewTime::at(timing)),
    );
    let conn = Connection::open(&path).expect("open");
    conn.execute("UPDATE cards SET mod = mod + 10 WHERE id = ?1", [card.id])
        .expect("external write");
    drop(conn);
    assert!(store.apply_review(&decision).is_err());
    assert_eq!(
        store.review_history().expect("history"),
        [] as [ranki_model::RevLog; 0]
    );
}

#[test]
fn replayed_review_is_rejected_when_the_stamp_does_not_advance() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .add_note(&note(&["twice", "answer"], &[]))
        .expect("add");
    let card = store
        .due_cards(DueCardsQuery::all(1), now_secs(&path))
        .expect("due")
        .pop()
        .expect("card");
    // Answer in the same second the card was written, so the decision
    // carries the card's current stamp verbatim.
    let timing =
        Timing::v1(card.modified, store.collection_created().expect("created"));
    let decision = FsrsScheduler::default().schedule(
        &card,
        ReviewAnswer::new(Rating::Good, ReviewTime::at(timing)),
    );
    store.apply_review(&decision).expect("first apply");
    let saved = store.card(card.id).expect("card").expect("exists");
    assert!(saved.modified > card.modified, "the stamp must advance");
    assert!(store.apply_review(&decision).is_err(), "a replay must fail");
    assert_eq!(store.review_history().expect("history").len(), 1);
}

#[test]
fn apply_reviews_rejects_a_replayed_decision() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .add_note(&note(&["batch twice", "answer"], &[]))
        .expect("add");
    let card = store
        .due_cards(DueCardsQuery::all(1), now_secs(&path))
        .expect("due")
        .pop()
        .expect("card");
    let timing = Timing::v1(
        now_secs(&path),
        store.collection_created().expect("created"),
    );
    let decision = FsrsScheduler::default().schedule(
        &card,
        ReviewAnswer::new(Rating::Good, ReviewTime::at(timing)),
    );
    store
        .apply_reviews(from_ref(&decision))
        .expect("first batch");
    assert!(
        store.apply_reviews(&[decision]).is_err(),
        "a replay must fail"
    );
    assert_eq!(store.review_history().expect("history").len(), 1);
}

#[test]
fn bury_card_refuses_a_suspended_card() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let ids = store
        .add_note(&note(&["bury", "answer"], &[]))
        .expect("add");
    let card = store.card(ids[0]).expect("card").expect("exists");
    store.suspend_card(&card).expect("suspend");
    let suspended = store.card(ids[0]).expect("card").expect("exists");
    assert_eq!(suspended.queue, CardQueue::Suspended);
    assert!(store.bury_card(&suspended).is_err());
    let saved = store.card(ids[0]).expect("card").expect("exists");
    assert_eq!(saved.queue, CardQueue::Suspended);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one WAL fixture covers the legacy and modern read paths"
)]
fn open_read_only_reads_uncheckpointed_legacy_wal_without_writing() {
    let (directory, path) = fixture();
    let writer = Connection::open(&path).expect("write connection");
    writer
        .pragma_update(None, "journal_mode", "wal")
        .expect("wal mode");
    let card_id = 41_i64;
    let log_id = 900_i64;
    writer
        .execute_batch(
            "UPDATE col SET crt = 1672531200, conf = '{\"schedVer\":1,\"rollover\":4}' WHERE id = 1; \
             INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, \
             lapses, left, odue, odid, flags, data) VALUES (41, 1, 1, 0, 0, 0, 2, 1, 60, 1, 2500, \
             1, 0, 1, 0, 0, 0, ''); \
             INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) \
             VALUES (900, 41, -1, 2, 1, 0, 2500, 100, 0);",
        )
        .expect("seed legacy rows");
    let wal = wal_path(&path);
    assert!(
        wal.is_file() && fs::metadata(&wal).expect("wal metadata").len() > 0
    );
    let main_only = tempfile::tempdir().expect("tempdir");
    let main_copy = main_only.path().join("main.anki2");
    fs::copy(&path, &main_copy).expect("copy main database");
    let main = Connection::open(&main_copy).expect("main only connection");
    let uncheckpointed: i64 = main
        .query_row(
            "SELECT COUNT(*) FROM cards WHERE id = ?1",
            [card_id],
            |row| row.get(0),
        )
        .expect("main only query");
    assert_eq!(uncheckpointed, 0, "legacy rows must be in the WAL");
    let before = file_hashes(directory.path());

    let store = Collection::open_read_only(&path).expect("open read only");
    assert!(store.is_read_only());
    assert_eq!(store.path(), path);
    let card = store.card(card_id).expect("card").expect("card exists");
    assert_eq!(card.card_type, CardType::Relearning);
    assert_eq!(card.queue, CardQueue::Learning);
    assert_eq!(card.factor, 2_500);
    let log = store.revlog(log_id).expect("revlog").expect("log exists");
    assert_eq!(log.ease, 3);
    let timing = store.timing(1_685_412_000).expect("timing");
    assert_eq!(file_hashes(directory.path()), before);

    store.close().expect("close");
    assert_eq!(file_hashes(directory.path()), before);

    let conn = read_only(&path);
    let (card_type, queue): (i64, i64) = conn
        .query_row(
            "SELECT type, queue FROM cards WHERE id = ?1",
            [card_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("raw card row");
    assert_eq!((card_type, queue), (2, 1));
    let ease: i64 = conn
        .query_row("SELECT ease FROM revlog WHERE id = ?1", [log_id], |row| {
            row.get(0)
        })
        .expect("raw revlog row");
    assert_eq!(ease, 2);
    let raw: String = conn
        .query_row("SELECT conf FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("conf");
    let configuration: Value = serde_json::from_str(&raw).expect("conf JSON");
    assert_eq!(configuration["schedVer"], 1);
    drop(conn);

    let writable = Collection::open(&path).expect("writable open");
    assert_eq!(writable.timing(1_685_412_000).expect("timing"), timing);
    let writable_card = writable.card(card_id).expect("card").expect("card");
    assert_eq!(writable_card.card_type, CardType::Relearning);
    let writable_log = writable.revlog(log_id).expect("revlog").expect("log");
    assert_eq!(writable_log.ease, 3);

    let modern_id = 42_i64;
    writer
        .execute_batch(
            "UPDATE col SET conf = '{\"schedVer\":2,\"rollover\":4}' WHERE id = 1; \
             INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, \
             lapses, left, odue, odid, flags, data) VALUES (42, 1, 1, 0, 0, 0, 2, 2, 60, 1, 2600, \
             1, 0, 1, 0, 0, 0, '');",
        )
        .expect("seed modern wal rows");
    assert!(
        fs::metadata(&wal).expect("wal metadata").len() > 0,
        "modern rows must be in the WAL"
    );
    let modern =
        Collection::open_read_only(&path).expect("open modern read only");
    let modern_card =
        modern.card(modern_id).expect("card").expect("card exists");
    assert_eq!(modern_card.card_type, CardType::Review);
    assert_eq!(modern_card.factor, 2_600);
    modern.close().expect("close modern");
    {
        let (_directory, path) = fixture();
        let card_id = {
            let mut store = Collection::open(&path).expect("open");
            let ids = store
                .add_note(&note(&["Front?", "Answer!"], &[]))
                .expect("note");
            ids[0]
        };
        let conn = Connection::open(&path).expect("write connection");
        let conf_text: String = conn
            .query_row("SELECT conf FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .expect("conf");
        let mut conf_json: Value =
            serde_json::from_str(&conf_text).expect("conf JSON");
        conf_json["schedVer"] = json!(1);
        conf_json
            .as_object_mut()
            .expect("conf object")
            .remove("creationOffset");
        let created = 1_672_531_200_i64;
        conn.execute(
            "UPDATE col SET crt = ?1 WHERE id = 1",
            rusqlite::params![created],
        )
        .expect("set creation stamp");
        let v1_conf = conf_json.to_string();
        conn.execute(
            "UPDATE col SET conf = ?1 WHERE id = 1",
            rusqlite::params![v1_conf],
        )
        .expect("set v1");
        conn.execute(
            "UPDATE cards SET type = 2, queue = 1 WHERE id = ?1",
            rusqlite::params![card_id],
        )
        .expect("v1 relearning card");
        for (id, ease, kind) in [(1_i64, 2_i64, 0_i64), (2, 3, 2), (3, 1, 1)] {
            conn.execute(
                "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) \
                 VALUES (?1, ?2, -1, ?3, 1, 0, 2500, 100, ?4)",
                rusqlite::params![id, card_id, ease, kind],
            )
            .expect("revlog");
        }
        drop(conn);
        let store = Collection::open(&path).expect("upgrade on open");
        let card = store.card(card_id).expect("card").expect("card present");
        assert_eq!(card.card_type, CardType::Relearning);
        let history = store.review_history().expect("history");
        let eases: Vec<u8> = history.iter().map(|log| log.ease).collect();
        assert_eq!(eases, vec![3, 4, 1]);
        let conn = read_only(&path);
        let upgraded_text: String = conn
            .query_row("SELECT conf FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .expect("conf");
        let upgraded: Value =
            serde_json::from_str(&upgraded_text).expect("conf JSON");
        assert_eq!(upgraded["schedVer"], 2);
        assert_eq!(upgraded["sched2021"], true);
        assert_eq!(
            upgraded["creationOffset"],
            ranki_storage::local_minutes_west(created).expect("offset")
        );
    }
}

#[test]
fn create_deck_skips_an_id_already_used_by_a_deck() {
    let (_directory, path) = fixture();

    let first_id = now_secs(&path)
        .saturating_mul(1_000)
        .saturating_add(1_000_000_001);
    {
        let conn = Connection::open(&path).expect("open raw");
        conn.execute(
            "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
             VALUES (?1, 'seed', 1, 0, -1, '', 'front', 0, 0, 0, '')",
            [first_id - 1],
        )
        .expect("seed note");
        let decks_text: String = conn
            .query_row("SELECT decks FROM col WHERE id = 1", [], |row| {
                row.get(0)
            })
            .expect("decks json");
        let mut decks: Value =
            serde_json::from_str(&decks_text).expect("parse decks");
        decks[first_id.to_string()] = json!({
            "id": first_id, "name": "First", "usn": -1, "mod": 0, "conf": 1,
            "desc": "", "dyn": 0, "collapsed": false, "browserCollapsed": false,
            "lrnToday": [0, 0], "revToday": [0, 0], "newToday": [0, 0],
            "timeToday": [0, 0], "extendNew": 0, "extendRev": 0
        });
        conn.execute(
            "UPDATE col SET decks = ?1 WHERE id = 1",
            [decks.to_string()],
        )
        .expect("seed deck");
    }

    let mut store = Collection::open(&path).expect("open");
    let second = store.create_deck("Second").expect("second deck");
    assert_ne!(second.id, first_id);
    let decks = store.decks().expect("decks");
    assert!(
        decks
            .iter()
            .any(|deck| deck.id == first_id && deck.name == "First")
    );
    assert!(
        decks
            .iter()
            .any(|deck| deck.id == second.id && deck.name == "Second")
    );
}

#[cfg(unix)]
#[test]
fn remove_deck_deletes_subtree_cards_notes_revlog_and_writes_graves() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let parent = store.create_deck("Work").expect("parent");
    let child = store.create_deck("Work::Notes").expect("child");
    let mut entry = note(&["question", "answer"], &["tag"]);
    entry.deck_id = child.id;
    let card_id = store.add_note(&entry).expect("add")[0];
    let card = store.card(card_id).expect("card").expect("exists");
    let note_id = card.note_id;
    let log_id = 9_002_i64;
    let decision = ReviewDecision {
        card: card.clone(),
        expected_modified: card.modified,
        expected_usn: card.usn,
        revlog: RevLog {
            id: log_id,
            card_id,
            usn: 0,
            ease: 3,
            interval: 4,
            last_interval: 0,
            factor: 2500,
            time_ms: 500,
            kind: RevLogKind::Review,
        },
    };
    store.apply_review(&decision).expect("review");

    store.remove_deck(parent.id).expect("remove");

    assert_eq!(store.decks().expect("decks").len(), 1);
    assert!(store.card(card_id).expect("card").is_none());
    assert!(store.note(note_id).expect("note").is_none());
    assert!(store.revlog(log_id).expect("revlog").is_none());
    let conn = read_only(&path);
    let mut statement = conn
        .prepare("SELECT oid, type FROM graves ORDER BY type, oid")
        .expect("prepare");
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .expect("query");
    let graves: Vec<_> = rows.map(|row| row.expect("row")).collect();
    assert!(graves.contains(&(card_id, 0)), "{graves:?}");
    assert!(graves.contains(&(note_id, 1)), "{graves:?}");
    assert!(graves.contains(&(parent.id, 2)), "{graves:?}");
    assert!(graves.contains(&(child.id, 2)), "{graves:?}");
    let decks_json: String = conn
        .query_row("SELECT decks FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("decks json");
    let parsed: Value = serde_json::from_str(&decks_json).expect("JSON");
    assert!(parsed.get(parent.id.to_string()).is_none());
    assert!(parsed.get(child.id.to_string()).is_none());
    assert!(parsed.get("1").is_some());
}

#[test]
fn apply_reviews_writes_a_batch_atomically() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let mut decisions = Vec::with_capacity(100);
    for index in 0..100_u32 {
        let ids = store
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![format!("card {index}"), "back".to_owned()],
                tags: Vec::new(),
            })
            .expect("add");
        let card = store.card(ids[0]).expect("card").expect("exists");
        let mut changed = card.clone();
        changed.queue = CardQueue::Review;
        changed.card_type = CardType::Review;
        changed.due = i64::from(index);
        changed.interval = 4;
        decisions.push(ReviewDecision {
            card: changed,
            expected_modified: card.modified,
            expected_usn: card.usn,
            revlog: RevLog {
                id: 20_000 + i64::from(index),
                card_id: card.id,
                usn: 0,
                ease: 3,
                interval: 4,
                last_interval: 0,
                factor: 2500,
                time_ms: 400,
                kind: RevLogKind::Review,
            },
        });
    }
    store.apply_reviews(&decisions).expect("batch");
    for (index, decision) in decisions.iter().enumerate() {
        let saved =
            store.card(decision.card.id).expect("card").expect("exists");
        assert_eq!(saved.queue, CardQueue::Review);
        assert_eq!(saved.interval, 4);
        assert_eq!(saved.due, i64::from(u32::try_from(index).expect("index")));
        let log = store
            .revlog(20_000 + i64::try_from(index).expect("index"))
            .expect("revlog")
            .expect("entry");
        assert_eq!(log.card_id, decision.card.id);
    }

    let refreshed = store
        .card(decisions[0].card.id)
        .expect("card")
        .expect("exists");
    let mut failing = ReviewDecision {
        card: refreshed.clone(),
        expected_modified: refreshed.modified,
        expected_usn: refreshed.usn,
        revlog: decisions[0].revlog.clone(),
    };
    failing.revlog.id = 90_000;
    failing.card.interval = 9;
    let mut missing = failing.clone();
    missing.card.id = -1;
    missing.revlog.id = 90_001;
    assert!(store.apply_reviews(&[failing, missing]).is_err());
    let saved = store
        .card(decisions[0].card.id)
        .expect("card")
        .expect("exists");
    assert_eq!(saved.interval, 4, "a failed batch writes nothing");
    assert!(store.revlog(90_000).expect("revlog").is_none());
    assert!(store.revlog(90_001).expect("revlog").is_none());
}

#[test]
fn duplicate_detection_uses_the_stored_checksum_input() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .add_note(&note(&["<b>x", "back"], &[]))
        .expect("markup note");
    assert!(store.add_note(&note(&["x", "back"], &[])).is_err());

    store
        .add_note(&note(&["<img src=\"sound.png\">y", "back"], &[]))
        .expect("media note");
    assert!(
        store
            .add_note(&note(&[" sound.png y", "back"], &[]))
            .is_err()
    );
}

#[test]
fn changing_the_note_type_reshapes_the_note_cards() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let ids = store
        .add_note(&note(&["front", "back"], &[]))
        .expect("add note");
    let first = store.card(ids[0]).expect("card").expect("exists");
    let connection = Connection::open(&path).expect("open sqlite");
    connection
        .execute(
            "UPDATE cards SET ivl = 42, reps = 9, queue = 2, type = 2 WHERE id = ?1",
            [first.id],
        )
        .expect("seed scheduling");
    connection
        .execute(
            "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, \
             type) VALUES (17, ?1, -1, 3, 42, 0, 2500, 1000, 1)",
            [first.id],
        )
        .expect("seed review log");
    drop(connection);

    let reversed = store
        .ensure_model(StockModelKind::BasicAndReversed)
        .expect("optional reversed model");
    let mut edited = store.note(first.note_id).expect("note").expect("exists");
    edited.model_id = reversed.id;
    store.update_note(&edited, 1).expect("change type");

    let cards = store.card_ids_for_note(first.note_id).expect("cards");
    assert_eq!(cards.len(), 2, "the reversed type adds its second card");
    let kept = store.card(cards[0]).expect("card").expect("exists");
    assert_eq!(kept.id, first.id, "the front card keeps its identity");
    assert_eq!(kept.ordinal, 0);
    assert_eq!(kept.interval, 42, "the front card keeps its scheduling");
    let added = store.card(cards[1]).expect("card").expect("exists");
    assert_eq!(added.ordinal, 1);
    assert_eq!(added.queue, CardQueue::New, "the reverse card is new");
    assert_eq!(added.deck_id, 1, "the new card lands in the note's deck");

    let basic = store
        .models()
        .expect("models")
        .into_iter()
        .find(|model| StockModelKind::of(model) == Some(StockModelKind::Basic))
        .expect("basic model");
    let mut back = store.note(first.note_id).expect("note").expect("exists");
    back.model_id = basic.id;
    store.update_note(&back, 1).expect("change type back");

    assert_eq!(
        store.card_ids_for_note(first.note_id).expect("cards"),
        [first.id],
        "the reverse card goes with the type that made it"
    );
    let connection = Connection::open(&path).expect("open sqlite");
    let logs: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM revlog WHERE cid = ?1",
            [added.id],
            |row| row.get(0),
        )
        .expect("count logs");
    assert_eq!(logs, 0, "the removed card takes its review log");
    let graves: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM graves WHERE oid = ?1 AND type = 0",
            [added.id],
            |row| row.get(0),
        )
        .expect("count graves");
    assert_eq!(graves, 1, "the removed card is logged for syncing");
}

fn set_conf_values(path: &Path, values: &[(&str, Value)]) {
    let conn = Connection::open(path).expect("write connection");
    let raw: String = conn
        .query_row("SELECT conf FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("conf");
    let mut parsed: Value = serde_json::from_str(&raw).expect("conf JSON");
    let object = parsed.as_object_mut().expect("conf object");
    for (key, value) in values {
        let _ = object.insert((*key).to_owned(), value.clone());
    }
    let stored = parsed.to_string();
    conn.execute(
        "UPDATE col SET conf = ?1 WHERE id = 1",
        rusqlite::params![stored],
    )
    .expect("store conf");
}

#[expect(
    clippy::too_many_arguments,
    reason = "the fixture inserts one complete card row"
)]
fn insert_queue_card(
    conn: &Connection,
    id: i64,
    note_id: i64,
    deck_id: i64,
    card_type: i64,
    queue: i64,
    due: i64,
) {
    conn.execute(
        "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, \
         lapses, left, odue, odid, flags, data) VALUES (?1, ?2, ?3, 0, 0, 0, ?4, ?5, ?6, 1, \
         2500, 0, 0, 0, 0, 0, 0, '')",
        rusqlite::params![id, note_id, deck_id, card_type, queue, due],
    )
    .expect("insert card");
}

#[test]
fn due_cards_applies_remaining_daily_limits_and_parent_limits() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let parent = store.create_deck("Parent").expect("parent");
    let child = store.create_deck("Parent::Child").expect("child");
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.new_per_day = 2;
    preset.reviews_per_day = 5;
    store.write_preset(&preset).expect("write preset");
    {
        let conn = Connection::open(&path).expect("write connection");
        for id in 10..15 {
            insert_queue_card(&conn, id, id, child.id, 0, 0, id);
        }
        for id in 20..23 {
            insert_queue_card(&conn, id, id, child.id, 2, 2, 0);
        }
    }

    let ids: Vec<_> = store
        .due_cards(DueCardsQuery::deck(child.id, 50), now)
        .expect("due")
        .into_iter()
        .map(|card| card.id)
        .collect();
    assert_eq!(ids.len(), 5, "two new and three review cards remain");
    assert_eq!(ids.iter().filter(|id| **id < 15).count(), 2);
    assert_eq!(ids.iter().filter(|id| **id >= 20).count(), 3);

    let mut parent_deck = store
        .effective_decks()
        .expect("decks")
        .into_iter()
        .find(|deck| deck.id == parent.id)
        .expect("parent deck");
    parent_deck.overrides.new_limit = Some(1);
    store.write_deck(&parent_deck).expect("write parent");
    set_conf_values(&path, &[("applyAllParentLimits", json!(true))]);
    let ids = store
        .due_cards(DueCardsQuery::deck(child.id, 50), now)
        .expect("limited by parent");
    assert_eq!(
        ids.iter()
            .filter(|card| card.queue == CardQueue::New)
            .count(),
        1
    );

    set_conf_values(&path, &[("newCardsIgnoreReviewLimit", json!(true))]);
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.reviews_per_day = 0;
    store.write_preset(&preset).expect("zero review limit");
    let ids = store
        .due_cards(DueCardsQuery::deck(child.id, 50), now)
        .expect("new ignores review limit");
    assert!(ids.iter().any(|card| card.queue == CardQueue::New));
    assert!(ids.iter().all(|card| card.queue != CardQueue::Review));
}

#[must_use]
pub const fn decision_time(decision: &ReviewDecision, fallback: i64) -> i64 {
    let secs = if decision.card.modified > 0 {
        decision.card.modified
    } else {
        fallback
    };
    secs.saturating_mul(1_000)
}

#[test]
fn prop_due_and_ivl_match_anki() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let store = Collection::open(&path).expect("open");
    let timing = store.timing(now).expect("timing");
    let today = i64::from(timing.days_elapsed);
    let cutoff = timing.next_day_at;
    let cards = [
        (10, "R0", 2, 2, today - 3, 10, 0),
        (11, "R1", 2, 2, today, 1, 0),
        (12, "R2", 2, 2, today + 2, 4, 0),
        (13, "R3", 2, 2, today + 7, 7, 0),
        (14, "L0", 1, 1, cutoff - 60, 1, 0),
        (15, "L1", 1, 1, cutoff + 60, 1, 0),
        (16, "L2", 1, 1, cutoff - 86_460, 1, 0),
        (17, "L3", 1, 1, cutoff + 86_460, 1, 0),
        (18, "D0", 3, 3, today - 1, 3, 0),
        (19, "P0", 2, 4, cutoff - 7_200, 5, 0),
        (20, "N0", 0, 0, 5, 0, 0),
        (21, "S0", 2, -1, today + 1, 6, 0),
        (22, "O0", 2, 2, 999, 9, today + 3),
    ];
    {
        let conn = Connection::open(&path).expect("write connection");
        for (id, _, card_type, queue, due, interval, original_due) in cards {
            conn.execute(
                "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data) \
                 VALUES (?1, ?2, 1, 0, 0, '', 'front', 'front', 0, 0, '')",
                rusqlite::params![id, format!("guid-{id}")],
            )
            .expect("note");
            insert_queue_card(&conn, id, id, 1, card_type, queue, due);
            conn.execute(
                "UPDATE cards SET ivl = ?1, odue = ?2 WHERE id = ?3",
                rusqlite::params![interval, original_due, id],
            )
            .expect("scheduling");
        }
    }
    let store = Collection::open(&path).expect("reopen");
    let labels: BTreeMap<i64, &str> =
        cards.iter().map(|(id, label, ..)| (*id, *label)).collect();
    let found = |query: &str| {
        let mut names: Vec<&str> = store
            .find_cards(query)
            .unwrap_or_else(|error| panic!("{query}: {error}"))
            .into_iter()
            .map(|id| labels[&id])
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(found("prop:due<-1"), ["R0"]);
    assert_eq!(found("prop:due<=-1"), ["D0", "L2", "R0"]);
    assert_eq!(found("prop:due=0"), ["L0", "L1", "P0", "R1"]);
    assert_eq!(found("prop:due=1"), ["L3"]);
    assert_eq!(found("prop:due>=1"), ["L3", "O0", "R2", "R3"]);
    assert_eq!(found("prop:due<=-3"), ["R0"]);
    assert_eq!(
        found("prop:due>-1"),
        ["L0", "L1", "L3", "O0", "P0", "R1", "R2", "R3"]
    );
    assert_eq!(
        found("prop:due!=0"),
        ["D0", "L2", "L3", "O0", "R0", "R2", "R3"]
    );
    assert_eq!(found("prop:due=3"), ["O0"], "a filtered card uses odue");
    assert_eq!(found("prop:due>=3"), ["O0", "R3"]);
    assert_eq!(found("prop:ivl=1"), ["L0", "L1", "L2", "L3", "R1"]);
    assert_eq!(found("prop:ivl>=5"), ["O0", "P0", "R0", "R3", "S0"]);
    assert_eq!(
        found("prop:ivl<4"),
        ["D0", "L0", "L1", "L2", "L3", "N0", "R1"]
    );
    assert_eq!(
        found("deck:Default prop:due<=0"),
        ["D0", "L0", "L1", "L2", "P0", "R0", "R1"]
    );
    assert!(store.find_cards("prop:ease>2").is_err());
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fabricated collection covers every operator"
)]
fn search_operators_match_anki_meanings() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let now_ms = now.saturating_mul(1_000);
    let mut labels = BTreeMap::new();
    let mut card_ids = BTreeMap::new();
    {
        let mut store = Collection::open(&path).expect("open");
        for (front, back, tags, label) in [
            ("dog alpha", "one", vec!["leech"], "A"),
            ("beta", "dog two", vec!["marked"], "B"),
            ("gamma dog", "three", vec![], "C"),
            ("delta", "four", vec![], "D"),
            ("echo", "five", vec![], "E"),
            ("foxtrot", "six", vec![], "F"),
        ] {
            let ids =
                store.add_note(&note(&[front, back], &tags)).expect("note");
            labels.insert(ids[0], label);
            card_ids.insert(label, ids[0]);
        }
        let reversed = store
            .ensure_model(StockModelKind::BasicOptionalReversed)
            .expect("optional reversed model");
        let mut wide = note(&["rev front", "rev back", "dog tail"], &[]);
        wide.model_id = reversed.id;
        let ids = store.add_note(&wide).expect("wide note");
        for id in &ids {
            labels.insert(*id, "G");
        }
        card_ids.insert("G", ids[0]);
    }
    let card = |label: &str| card_ids[label];
    {
        let conn = Connection::open(&path).expect("write connection");
        for (label, card_type, ivl, reps, lapses) in [
            ("A", 2, 25, 12, 3),
            ("B", 2, 10, 4, 1),
            ("C", 2, 21, 0, 0),
            ("D", 0, 0, 0, 0),
            ("E", 0, 0, 0, 0),
            ("F", 0, 0, 0, 0),
        ] {
            conn.execute(
                "UPDATE cards SET type = ?1, ivl = ?2, reps = ?3, lapses = ?4 \
                 WHERE id = ?5",
                rusqlite::params![card_type, ivl, reps, lapses, card(label)],
            )
            .expect("card update");
        }
        let note_b = conn
            .query_row(
                "SELECT nid FROM cards WHERE id = ?1",
                rusqlite::params![card("B")],
                |row| row.get::<_, i64>(0),
            )
            .expect("note B");
        conn.execute("UPDATE notes SET mod = 0", [])
            .expect("clear note mod");
        conn.execute(
            "UPDATE notes SET mod = ?1 WHERE id = ?2",
            rusqlite::params![now, note_b],
        )
        .expect("note mod");
        conn.execute(
            "UPDATE cards SET nid = ?1 WHERE id = ?2",
            rusqlite::params![now_ms - 10 * 86_400_000, card("F")],
        )
        .expect("old note id");
        for (id, label, ease, time_ms) in [
            (now_ms, "A", 3, 12_500),
            (now_ms - 1_000, "A", 2, 3_000),
            (now_ms - 2_000, "B", 1, 3_000),
            (now_ms - 10 * 86_400_000, "C", 4, 60_000),
        ] {
            conn.execute(
                "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, \
                 time, type) VALUES (?1, ?2, -1, ?3, 1, 0, 2500, ?4, 1)",
                rusqlite::params![id, card(label), ease, time_ms],
            )
            .expect("revlog");
        }
    }
    let store = Collection::open(&path).expect("reopen");
    let found = |query: &str| {
        let mut names: Vec<&str> = store
            .find_cards(query)
            .unwrap_or_else(|error| panic!("{query}: {error}"))
            .iter()
            .map(|id| labels[id])
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(found("is:mature"), ["A", "C"]);
    assert_eq!(found("is:young"), ["B"]);
    assert_eq!(found("is:leech"), ["A"]);
    assert_eq!(found("is:marked"), ["B"]);
    assert_eq!(found("prop:reps>=4"), ["A", "B"]);
    assert_eq!(found("prop:lapses>1"), ["A"]);
    assert_eq!(found("prop:secs>10"), ["A", "C"]);
    assert_eq!(found("prop:secs=15"), ["A"]);
    assert_eq!(found("prop:time=3"), ["B"]);
    assert_eq!(found("added:1"), ["A", "B", "C", "D", "E", "G", "G"]);
    assert_eq!(found("added:30"), ["A", "B", "C", "D", "E", "F", "G", "G"]);
    assert_eq!(found("edited:1"), ["B"]);
    assert_eq!(found("rated:1"), ["A", "B"]);
    assert_eq!(found("rated:1:1"), ["B"]);
    assert_eq!(found("rated:1:3"), ["A"]);
    assert_eq!(found("rated:30"), ["A", "B", "C"]);
    assert_eq!(
        found(&format!("cid:{},{}", card("A"), card("C"))),
        ["A", "C"]
    );
    let note_b = store.card(card("B")).expect("card").expect("card").note_id;
    assert_eq!(found(&format!("nid:{note_b}")), ["B"]);
    assert_eq!(found("Front:dog"), ["A", "C"]);
    assert_eq!(found("front:dog"), ["A", "C"]);
    assert_eq!(found("Fr*:dog"), ["A", "C"]);
    assert_eq!(found("Back:dog"), ["B"]);
    assert_eq!(found("\"Add Reverse:dog\""), ["G", "G"]);
    assert_eq!(store.browse_cards("Front:dog").expect("browse").len(), 2);
    for query in [
        "Nope:dog",
        "added:abc",
        "rated:1:9",
        "rated:x",
        "cid:12x",
        "cid:",
        "prop:reps<-1",
    ] {
        assert!(store.find_cards(query).is_err(), "{query}");
    }
    {
        let (_directory, path) = fixture();
        let mut store = Collection::open(&path).expect("open");
        let mut labels = BTreeMap::new();
        for (front, label) in [
            ("alpha", "A"),
            ("beta", "B"),
            ("gamma", "C"),
            ("alpha beta", "AB"),
            ("this or that", "OR"),
            ("meet at 12:30", "T"),
        ] {
            let ids =
                store.add_note(&note(&[front, "back"], &[])).expect("note");
            labels.insert(ids[0], label);
        }
        let found = |query: &str| {
            let mut names: Vec<&str> = store
                .find_cards(query)
                .unwrap_or_else(|error| panic!("{query}: {error}"))
                .iter()
                .map(|id| labels[id])
                .collect();
            names.sort_unstable();
            names
        };
        assert_eq!(found("alpha OR beta"), ["A", "AB", "B"]);
        assert_eq!(found("alpha beta OR gamma"), ["AB", "C"]);
        assert_eq!(found("alpha -beta"), ["A"]);
        assert_eq!(found("-beta"), ["A", "C", "OR", "T"]);
        assert_eq!(found("-(alpha OR beta)"), ["C", "OR", "T"]);
        assert_eq!(found("\"12:30\""), ["T"]);
        assert_eq!(found("12\\:30"), ["T"]);
        assert_eq!(found("alpha (beta OR gamma)"), ["AB"]);
        assert_eq!(found("\"or\""), ["OR"]);
        assert!(store.find_cards("bogus:1").is_err());
        assert!(store.find_cards("alpha bogus:1").is_err());
        assert!(store.browse_cards("bogus:1").is_err());
        assert!(store.find_cards("alpha OR").is_err());
    }
}

#[test]
fn load_balancer_toggle_disables_the_window() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let added = store
        .add_note(&note(&["Front", "Back"], &[]))
        .expect("note");
    let card_id = added[0];
    let card = store.card(card_id).expect("card").expect("card");
    let now = now_secs(&path);
    let timing = store.timing(now).expect("timing");
    assert!(
        store
            .load_balance(&card, &timing)
            .expect("load balance")
            .is_some()
    );

    let conn = Connection::open(&path).expect("connection");
    let text: String = conn
        .query_row("SELECT conf FROM col WHERE id = 1", [], |row| row.get(0))
        .expect("conf");
    let mut parsed: Value = serde_json::from_str(&text).expect("conf json");
    parsed["loadBalancerEnabled"] = json!(false);
    parsed["fsrs"] = json!(false);
    conn.execute(
        "UPDATE col SET conf = ?1 WHERE id = 1",
        [serde_json::to_string(&parsed).expect("conf text")],
    )
    .expect("write conf");
    drop(conn);

    let reopened = Collection::open(&path).expect("reopen");
    let timing = reopened.timing(now).expect("timing");
    assert!(!reopened.load_balancer_enabled().expect("toggle"));
    assert!(
        reopened
            .load_balance(&card, &timing)
            .expect("load balance")
            .is_none()
    );
    let warnings = reopened.collection_warnings().expect("warnings");
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("FSRS disabled"));
}

fn preset_with_minimum(
    store: &Collection,
    minimum: u32,
) -> ranki_model::DeckPreset {
    let mut preset = store.preset(1).expect("preset").expect("default preset");
    preset.new_per_day_minimum = minimum;
    preset.new_per_day = 0;
    preset.reviews_per_day = 0;
    preset
}

#[test]
fn new_per_day_minimum_guarantees_new_cards() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .write_preset(&preset_with_minimum(&store, 2))
        .expect("write preset");
    let deck = store.create_deck("Guaranteed").expect("deck");
    for index in 0..5 {
        let mut fields = note(&["Front", "Back"], &[]);
        fields.deck_id = deck.id;
        fields.fields = vec![format!("Q{index}"), String::from("A")];
        store.add_note(&fields).expect("note");
    }
    let due = store
        .due_cards(DueCardsQuery::deck(deck.id, 10), now_secs(&path))
        .expect("due cards");
    let new_in_deck = due
        .iter()
        .filter(|card| card.queue == CardQueue::New)
        .count();
    assert_eq!(new_in_deck, 2);
}

fn mark_introduced(store: &Collection, deck_id: ranki_model::Id, count: i32) {
    let today = store
        .timing(store.collection_created().expect("created"))
        .expect("timing")
        .days_elapsed;
    let mut row = store
        .effective_decks()
        .expect("decks")
        .into_iter()
        .find(|deck| deck.id == deck_id)
        .expect("deck row");
    row.common.last_day_studied = today;
    row.common.new_studied = count;
    store.write_deck(&row).expect("write deck");
}

fn add_notes(store: &mut Collection, deck_id: ranki_model::Id, count: usize) {
    for index in 0..count {
        let mut fields = note(&["Front", "Back"], &[]);
        fields.deck_id = deck_id;
        fields.fields = vec![format!("Q{index}"), String::from("A")];
        store.add_note(&fields).expect("note");
    }
}

#[test]
fn guarantee_counts_each_introduction_once_in_nested_decks() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    store
        .write_preset(&preset_with_minimum(&store, 2))
        .expect("write preset");
    let parent = store.create_deck("Parent").expect("parent");
    let child = store.create_deck("Parent::Child").expect("child");
    mark_introduced(&store, child.id, 1);
    mark_introduced(&store, parent.id, 1);
    add_notes(&mut store, child.id, 5);
    let due = store
        .due_cards(DueCardsQuery::all(10), now_secs(&path))
        .expect("due cards");
    let new_in_child = due
        .iter()
        .filter(|card| card.deck_id == child.id && card.queue == CardQueue::New)
        .count();
    assert_eq!(new_in_child, 1);
    {
        let (_directory, path) = fixture();
        let mut store = Collection::open(&path).expect("open");
        store
            .write_preset(&preset_with_minimum(&store, 0))
            .expect("write preset");
        let mut child_preset = preset_with_minimum(&store, 2);
        child_preset.id = 2;
        child_preset.name = String::from("Child preset");
        store
            .write_preset(&child_preset)
            .expect("write child preset");
        let parent = store.create_deck("Parent").expect("parent");
        let child = store.create_deck("Parent::Child").expect("child");
        let mut child_row = store
            .effective_decks()
            .expect("decks")
            .into_iter()
            .find(|deck| deck.id == child.id)
            .expect("child row");
        child_row.preset_id = 2;
        store.write_deck(&child_row).expect("write child");
        add_notes(&mut store, child.id, 5);
        let due = store
            .due_cards(DueCardsQuery::deck(parent.id, 10), now_secs(&path))
            .expect("due cards");
        let new_in_child = due
            .iter()
            .filter(|card| {
                card.deck_id == child.id && card.queue == CardQueue::New
            })
            .count();
        assert_eq!(new_in_child, 2);
    }
}

fn subdeck_minimum_totals(parent_reviews_per_day: u32) -> (usize, usize) {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let mut parent_preset =
        store.preset(1).expect("preset").expect("default preset");
    parent_preset.new_per_day = 20;
    parent_preset.reviews_per_day = parent_reviews_per_day;
    parent_preset.new_per_day_minimum = 0;
    store
        .write_preset(&parent_preset)
        .expect("write parent preset");
    let parent = store.create_deck("Parent").expect("parent");
    let mut children = Vec::new();
    for (index, name) in ["Parent::A", "Parent::B"].into_iter().enumerate() {
        let mut child_preset = parent_preset.clone();
        child_preset.id =
            2_i64.saturating_add(i64::try_from(index).expect("index"));
        child_preset.name = format!("Child preset {index}");
        child_preset.reviews_per_day = 200;
        child_preset.new_per_day_minimum = 20;
        store
            .write_preset(&child_preset)
            .expect("write child preset");
        let child = store.create_deck(name).expect("child");
        let mut row = store
            .effective_decks()
            .expect("decks")
            .into_iter()
            .find(|deck| deck.id == child.id)
            .expect("child row");
        row.preset_id = child_preset.id;
        store.write_deck(&row).expect("write child");
        children.push(child);
    }
    let conn = Connection::open(&path).expect("connection");
    for (index, child) in children.iter().enumerate() {
        let base = 100_i64.saturating_add(
            100_i64.saturating_mul(i64::try_from(index).expect("index")),
        );
        for offset in 0..30 {
            let id = base.saturating_add(offset);
            insert_queue_card(&conn, id, id, child.id, 0, 0, id);
        }
    }
    drop(conn);
    let new_total = |deck_id: Option<ranki_model::Id>| {
        let query = deck_id.map_or_else(
            || DueCardsQuery::all(100),
            |id| DueCardsQuery::deck(id, 100),
        );
        store
            .due_cards(query, now_secs(&path))
            .expect("due cards")
            .iter()
            .filter(|card| card.queue == CardQueue::New)
            .count()
    };
    (new_total(None), new_total(Some(parent.id)))
}

#[test]
fn parent_new_limit_caps_subdeck_preset_minimums() {
    assert_eq!(subdeck_minimum_totals(200), (20, 20));
    assert_eq!(subdeck_minimum_totals(10), (10, 10));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "retention reschedule with its idempotence recheck reads as one scenario"
)]
fn reschedule_rewrites_due_after_a_retention_change() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let card_id;
    {
        let mut store = Collection::open(&path).expect("open");
        let deck = store.create_deck("Retentions").expect("deck");
        let mut fields = note(&["Front", "Back"], &[]);
        fields.deck_id = deck.id;
        card_id = store.add_note(&fields).expect("note")[0];
        let conn = Connection::open(&path).expect("connection");
        let created = now.saturating_sub(30 * 86_400);
        let last_review = now.saturating_sub(20 * 86_400);
        conn.execute("UPDATE col SET crt = ?1 WHERE id = 1", [created])
            .expect("age the collection");
        conn.execute(
            "UPDATE cards SET type = 2, queue = 2, due = 20, ivl = 10, \
             reps = 5, data = ?1 WHERE id = ?2",
            rusqlite::params![
                format!(r#"{{"s":10.0,"d":5.0,"lrt":{last_review}}}"#),
                card_id
            ],
        )
        .expect("seed review card");
        conn.execute(
            "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) \
             VALUES (?1, ?2, -1, 3, 10, 0, 2500, 100, 0)",
            rusqlite::params![last_review.saturating_mul(1_000), card_id],
        )
        .expect("seed review log");
    }
    let mut store = Collection::open(&path).expect("reopen");
    let deck_id = store.card(card_id).expect("card").expect("card").deck_id;
    let mut settings = store
        .deck_settings(deck_id)
        .expect("settings")
        .expect("settings");
    settings.desired_retention = 0.99;
    store
        .write_deck_settings(deck_id, &settings)
        .expect("write settings");
    assert_eq!(
        store
            .reschedule_deck(deck_id, &ranki_model::Settings::default())
            .expect("reschedule"),
        1
    );
    let card = store.card(card_id).expect("card").expect("card");
    assert_eq!(card.interval, 1);
    assert!(card.due > 0 && card.due < 20, "due {}", card.due);
    let history = store.review_history().expect("history");
    assert!(history.iter().any(|log| {
        log.card_id == card_id && log.kind == RevLogKind::Rescheduled
    }));
    assert_eq!(
        store
            .reschedule_deck(deck_id, &ranki_model::Settings::default())
            .expect("reschedule again"),
        0
    );
    {
        let (_directory, path) = fixture();
        let mut store = Collection::open(&path).expect("open");
        store
            .write_preset(&preset_with_minimum(&store, 2))
            .expect("write preset");
        let parent = store.create_deck("Parent").expect("parent");
        let child = store.create_deck("Parent::Child").expect("child");
        let mut parent_row = store
            .effective_decks()
            .expect("decks")
            .into_iter()
            .find(|deck| deck.id == parent.id)
            .expect("parent row");
        parent_row.overrides.new_limit = Some(0);
        store.write_deck(&parent_row).expect("write parent");
        for index in 0..5 {
            let mut fields = note(&["Front", "Back"], &[]);
            fields.deck_id = child.id;
            fields.fields = vec![format!("Q{index}"), String::from("A")];
            store.add_note(&fields).expect("note");
        }
        let due = store
            .due_cards(DueCardsQuery::all(10), now_secs(&path))
            .expect("due cards");
        let new_in_child = due
            .iter()
            .filter(|card| {
                card.deck_id == child.id && card.queue == CardQueue::New
            })
            .count();
        assert_eq!(new_in_child, 2);
    }
    {
        let (_directory, path) = fixture();
        let mut store = Collection::open(&path).expect("open");
        store
            .write_preset(&preset_with_minimum(&store, 2))
            .expect("write preset");
        let selected = store.create_deck("Selected").expect("selected");
        let sibling = store.create_deck("Sibling").expect("sibling");
        mark_introduced(&store, sibling.id, 1);
        add_notes(&mut store, selected.id, 5);
        let due = store
            .due_cards(DueCardsQuery::deck(selected.id, 10), now_secs(&path))
            .expect("due cards");
        let new_in_selected = due
            .iter()
            .filter(|card| {
                card.deck_id == selected.id && card.queue == CardQueue::New
            })
            .count();
        assert_eq!(new_in_selected, 1);
    }
}

#[test]
fn forecast_counts_cards_done_today_once() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let done = store
        .add_note(&note(&["done", "answer"], &[]))
        .expect("add")[0];
    let later = store
        .add_note(&note(&["later", "answer"], &[]))
        .expect("add")[0];
    let timing = store.timing(now).expect("timing");
    let today = i64::from(timing.days_elapsed);
    let day_start = timing
        .next_day_at
        .saturating_sub(86_400)
        .saturating_mul(1_000);
    let conn = Connection::open(&path).expect("connection");
    conn.execute(
        "UPDATE cards SET type = 2, queue = 2, due = ?1 WHERE id = ?2",
        rusqlite::params![today.saturating_add(5), done],
    )
    .expect("reschedule done card");
    conn.execute(
        "UPDATE cards SET type = 2, queue = 2, due = ?1 WHERE id = ?2",
        rusqlite::params![today, later],
    )
    .expect("leave later card due today");
    for (id, card_id, kind) in [
        (day_start.saturating_add(1), done, 1),
        (day_start.saturating_add(2), done, 1),
        (day_start.saturating_add(3), later, 4),
        (day_start.saturating_add(4), later, 5),
        (day_start.saturating_sub(1), later, 1),
    ] {
        conn.execute(
            "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) \
             VALUES (?1, ?2, -1, 3, 5, 1, 2500, 100, ?3)",
            rusqlite::params![id, card_id, kind],
        )
        .expect("seed review log");
    }
    drop(conn);
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(
        forecast.done_today, 1,
        "done card counts once, manual and rescheduled rows do not"
    );
    assert_eq!(forecast.counts[0], 1, "later card is still due today");
}

#[test]
fn forecast_spreads_new_cards_over_future_days() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    for index in 0..5 {
        store
            .add_note(&note(&[&format!("new {index}"), "answer"], &[]))
            .expect("add");
    }
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.new_per_day = 2;
    store.write_preset(&preset).expect("write preset");
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.counts, [2, 2, 1, 0, 0, 0, 0]);
}

#[test]
fn forecast_counts_new_cards_once_for_nested_decks() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let parent = store.create_deck("Parent").expect("parent");
    let child = store.create_deck("Parent::Child").expect("child");
    for deck_id in [parent.id, child.id] {
        for index in 0..(if deck_id == parent.id { 2 } else { 3 }) {
            store
                .add_note(&NewNote {
                    model_id: 1,
                    deck_id,
                    fields: vec![
                        format!("nested {deck_id} {index}"),
                        "answer".to_owned(),
                    ],
                    tags: Vec::new(),
                })
                .expect("add");
        }
    }
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.new_per_day = 2;
    store.write_preset(&preset).expect("write preset");
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(
        forecast.counts,
        [2, 2, 1, 0, 0, 0, 0],
        "the parent limit and new cards count once for nested decks"
    );
}

#[test]
fn forecast_respects_subdeck_new_limits() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let _parent = store.create_deck("Parent").expect("parent");
    let child = store.create_deck("Parent::Child").expect("child");
    for index in 0..10 {
        store
            .add_note(&NewNote {
                model_id: 1,
                deck_id: child.id,
                fields: vec![format!("nested {index}"), "answer".to_owned()],
                tags: Vec::new(),
            })
            .expect("add");
    }
    let mut config = store
        .effective_decks()
        .expect("decks")
        .into_iter()
        .find(|deck| deck.id == child.id)
        .expect("child config");
    config.overrides.new_limit = Some(2);
    store.write_deck(&config).expect("write child");
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.counts, [2, 2, 2, 2, 2, 0, 0]);
}

#[test]
fn forecast_caps_new_cards_by_future_reviews() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    for index in 0..60 {
        store
            .add_note(&note(&[&format!("new {index}"), "answer"], &[]))
            .expect("add");
    }
    let mut review_ids = Vec::new();
    for index in 0..10 {
        review_ids.push(
            store
                .add_note(&note(&[&format!("review {index}"), "answer"], &[]))
                .expect("add")[0],
        );
    }
    let timing = store.timing(now).expect("timing");
    let tomorrow = i64::from(timing.days_elapsed).saturating_add(1);
    {
        let conn = Connection::open(&path).expect("connection");
        for card_id in review_ids {
            conn.execute(
                "UPDATE cards SET type = 2, queue = 2, due = ?1, ivl = 1, reps = 1 \
                 WHERE id = ?2",
                rusqlite::params![tomorrow, card_id],
            )
            .expect("reschedule review");
        }
    }
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.new_per_day = 20;
    preset.reviews_per_day = 20;
    store.write_preset(&preset).expect("write preset");
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(
        forecast.counts,
        [20, 20, 20, 10, 0, 0, 0],
        "tomorrow's 10 reviews leave room for only 10 new cards"
    );
}

#[test]
fn forecast_consumes_today_under_subdeck_limits() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let parent = store.create_deck("Parent").expect("parent");
    let first = store.create_deck("Parent::First").expect("first");
    let second = store.create_deck("Parent::Second").expect("second");
    for deck_id in [first.id, second.id] {
        for index in 0..10 {
            store
                .add_note(&NewNote {
                    model_id: 1,
                    deck_id,
                    fields: vec![
                        format!("nested {deck_id} {index}"),
                        "answer".to_owned(),
                    ],
                    tags: Vec::new(),
                })
                .expect("add");
        }
    }
    let mut configs = store.effective_decks().expect("decks");
    for config in &mut configs {
        if config.id == parent.id {
            config.overrides.new_limit = Some(10);
        } else if config.id == first.id {
            config.overrides.new_limit = Some(1);
        } else if config.id == second.id {
            config.overrides.new_limit = Some(10);
        }
    }
    for config in &configs {
        if matches!(config.id, id if id == parent.id || id == first.id || id == second.id)
        {
            store.write_deck(config).expect("write deck");
        }
    }
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.counts, [10, 2, 1, 1, 1, 1, 1]);
}

#[test]
fn forecast_counts_reviewed_new_cards_as_done_and_keeps_tomorrow() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    for index in 0..60 {
        store
            .add_note(&note(&[&format!("new {index}"), "answer"], &[]))
            .expect("add");
    }
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.new_per_day = 20;
    store.write_preset(&preset).expect("write preset");
    let cards = store
        .due_cards(DueCardsQuery::all(20), now)
        .expect("due cards");
    assert_eq!(cards.len(), 20);
    let timing = Timing::v1(now, store.collection_created().expect("created"));
    let scheduler = FsrsScheduler::default();
    for card in &cards {
        let decision = scheduler.schedule(
            card,
            ReviewAnswer::new(Rating::Good, ReviewTime::at(timing)),
        );
        store.apply_review(&decision).expect("apply");
    }
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.done_today, 20);
    assert_eq!(
        forecast.counts[1..3],
        [20, 20],
        "the rest of the new cards keep the next daily allowances"
    );
    assert_eq!(forecast.counts[3], 0);
}

#[test]
fn forecast_counts_reviewed_cards_today_as_done() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    for index in 0..10 {
        store
            .add_note(&note(&[&format!("review {index}"), "answer"], &[]))
            .expect("add");
    }
    let timing = store.timing(now).expect("timing");
    let today = i64::from(timing.days_elapsed);
    {
        let conn = Connection::open(&path).expect("connection");
        conn.execute(
            "UPDATE cards SET type = 2, queue = 2, due = ?1, ivl = 1, reps = 1",
            rusqlite::params![today],
        )
        .expect("make reviews due today");
    }
    let before = store.due_forecast(7, now).expect("forecast");
    assert_eq!(before.counts[0], 10);
    let cards = store
        .due_cards(DueCardsQuery::all(10), now)
        .expect("due cards");
    assert_eq!(cards.len(), 10);
    let scheduler = FsrsScheduler::default();
    let review_time = ReviewTime::at(Timing::v1(
        now,
        store.collection_created().expect("created"),
    ));
    for card in &cards {
        let decision = scheduler
            .schedule(card, ReviewAnswer::new(Rating::Good, review_time));
        store.apply_review(&decision).expect("apply");
    }
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.done_today, 10);
    assert_eq!(forecast.counts[0], 0);
    assert_eq!(
        forecast.counts.iter().skip(1).sum::<usize>(),
        10,
        "the answered cards move to their new days"
    );
}

#[test]
fn forecast_caps_today_at_reviews_per_day() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let mut card_ids = Vec::new();
    for index in 0..10 {
        card_ids.push(
            store
                .add_note(&note(
                    &[&format!("forecast review {index}"), "answer"],
                    &[],
                ))
                .expect("add")[0],
        );
    }
    let timing = store.timing(now).expect("timing");
    let today = i64::from(timing.days_elapsed);
    {
        let conn = Connection::open(&path).expect("connection");
        for (index, card_id) in card_ids.iter().enumerate() {
            let due = match index {
                0..=5 => today,
                6..=7 => today + 1,
                _ => today + 3,
            };
            conn.execute(
                "UPDATE cards SET type = 2, queue = 2, due = ?1 WHERE id = ?2",
                rusqlite::params![due, card_id],
            )
            .expect("reschedule");
        }
    }
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.counts, [6, 2, 0, 2, 0, 0, 0]);

    let mut preset = store.presets().expect("presets")[0].clone();
    preset.reviews_per_day = 2;
    store.write_preset(&preset).expect("write preset");
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(
        forecast.counts,
        [2, 2, 0, 2, 0, 0, 0],
        "today caps at reviews per day, later scheduled days stay"
    );

    preset.reviews_per_day = 0;
    store.write_preset(&preset).expect("write preset");
    let forecast = store.due_forecast(7, now).expect("forecast");
    assert_eq!(forecast.counts, [0, 2, 0, 2, 0, 0, 0]);
}

#[test]
fn capped_stats_caps_new_and_review_at_the_parent_limit() {
    let (_directory, path) = fixture();
    let now = now_secs(&path);
    let mut store = Collection::open(&path).expect("open");
    let parent = store.create_deck("Parent").expect("parent");
    let child = store.create_deck("Parent::Child").expect("child");
    let mut preset = store.presets().expect("presets")[0].clone();
    preset.new_per_day = 2;
    preset.reviews_per_day = 1;
    store.write_preset(&preset).expect("write preset");
    set_conf_values(&path, &[("newCardsIgnoreReviewLimit", json!(true))]);
    for deck_id in [parent.id, child.id] {
        for index in 0..(if deck_id == parent.id { 2 } else { 3 }) {
            store
                .add_note(&NewNote {
                    model_id: 1,
                    deck_id,
                    fields: vec![
                        format!("capped {deck_id} {index}"),
                        "answer".to_owned(),
                    ],
                    tags: Vec::new(),
                })
                .expect("add");
        }
    }
    {
        let conn = Connection::open(&path).expect("connection");
        for id in 20..23 {
            insert_queue_card(&conn, id, id, child.id, 2, 2, 0);
        }
    }
    let uncapped = store.stats(None, now).expect("uncapped stats");
    assert_eq!(uncapped.new_cards, 5);
    assert_eq!(uncapped.review_cards, 3);
    assert_eq!(uncapped.total_cards, 8);
    let global = store.capped_stats(None, now).expect("capped stats");
    assert_eq!(global.new_cards, 2, "the parent cap counts the child once");
    assert_eq!(global.review_cards, 1);
    assert_eq!(global.total_cards, 8);
    let parent_stats = store
        .capped_stats(Some(parent.id), now)
        .expect("parent capped stats");
    assert_eq!(parent_stats.new_cards, 2);
    assert_eq!(parent_stats.review_cards, 1);
    assert_eq!(parent_stats.total_cards, 8);
    let child_stats = store
        .capped_stats(Some(child.id), now)
        .expect("child capped stats");
    assert_eq!(child_stats.new_cards, 2);
    assert_eq!(child_stats.review_cards, 1);
    assert_eq!(child_stats.total_cards, 6);
    let due = store
        .due_cards(DueCardsQuery::all(50), now)
        .expect("due cards");
    assert_eq!(
        due.len(),
        global.new_cards + global.learning_cards + global.review_cards,
        "global capped stats match the due queue"
    );
}
