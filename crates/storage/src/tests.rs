//! Unit tests for the collection store operations.

use ranki_model::NewNote;
use ranki_model::RevLog;
use ranki_model::RevLogKind;
use ranki_model::ReviewDecision;
use ranki_model::Store;

use super::Collection;

#[cfg(unix)]
#[test]
fn scratch_dir_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let directory = super::store::scratch_dir().unwrap();
    let mode = directory.path().metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0);
}

#[test]
fn card_source_uses_rowid_scan_only_for_broad_deck_filters() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        })
        .unwrap();

    let deck = collection.search_query_timed("deck:Default").unwrap();
    assert_eq!(
        collection.card_source(&deck).unwrap(),
        "cards c NOT INDEXED"
    );
    let due = collection.search_query_timed("is:due").unwrap();
    assert_eq!(collection.card_source(&due).unwrap(), "cards c");
    let mixed = collection
        .search_query_timed("deck:Default is:due")
        .unwrap();
    assert_eq!(collection.card_source(&mixed).unwrap(), "cards c");
    let field = collection.search_query_timed("front").unwrap();
    assert_eq!(
        collection.card_source(&field).unwrap(),
        "cards c JOIN notes n ON n.id = c.nid"
    );
}
#[test]
fn review_history_returns_logs_in_card_order() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let ids = collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        })
        .unwrap();
    let card = collection.card(ids[0]).unwrap().unwrap();
    let log = RevLog {
        id: 1_700_000_000_000,
        card_id: card.id,
        usn: 0,
        ease: 3,
        interval: 1,
        last_interval: 0,
        factor: 2_500,
        time_ms: 100,
        kind: RevLogKind::Review,
    };
    collection
        .apply_review(&ReviewDecision {
            card: card.clone(),
            expected_modified: card.modified,
            expected_usn: card.usn,
            revlog: log.clone(),
        })
        .unwrap();
    let history = collection.review_history().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, log.id);
    assert_eq!(history[0].card_id, log.card_id);
    assert_eq!(history[0].kind, RevLogKind::Review);
}

#[test]
fn update_note_keeps_cards_and_moves_them_to_the_chosen_deck() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let ids = collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        })
        .unwrap();
    let card = collection.card(ids[0]).unwrap().unwrap();
    let mut note = collection.note(card.note_id).unwrap().unwrap();
    note.fields = vec![String::from("new front"), String::from("new back")];
    note.tags = vec![String::from("edited")];
    let other = collection.create_deck("Other").unwrap();

    collection.update_note(&note, other.id).unwrap();

    let saved = collection.note(note.id).unwrap().unwrap();
    assert_eq!(saved.fields, note.fields);
    assert_eq!(saved.tags, note.tags);
    let saved_card = collection.card(card.id).unwrap().unwrap();
    assert_eq!(saved_card.deck_id, other.id);
    assert_eq!(saved_card.reps, card.reps);
}

#[test]
fn remove_card_deletes_its_log_and_orphan_note() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let ids = collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        })
        .unwrap();
    let card = collection.card(ids[0]).unwrap().unwrap();
    let note_id = card.note_id;
    let log = RevLog {
        id: 1_700_000_000_000,
        card_id: card.id,
        usn: 0,
        ease: 3,
        interval: 1,
        last_interval: 0,
        factor: 2_500,
        time_ms: 100,
        kind: RevLogKind::Review,
    };
    collection
        .apply_review(&ReviewDecision {
            card: card.clone(),
            expected_modified: card.modified,
            expected_usn: card.usn,
            revlog: log,
        })
        .unwrap();

    collection.remove_card(card.id).unwrap();

    assert!(collection.card(card.id).unwrap().is_none());
    assert!(collection.note(note_id).unwrap().is_none());
    assert_eq!(collection.review_history().unwrap().len(), 0);
    let grave: i64 = collection
        .conn
        .query_row(
            "SELECT COUNT(*) FROM graves WHERE oid = ?1 AND type = 0",
            [card.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(grave, 1);
}

#[test]
fn removing_one_cloze_card_keeps_the_shared_note() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let model = collection
        .ensure_model(ranki_model::StockModelKind::Cloze)
        .unwrap();
    let ids = collection
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec![
                String::from("{{c1::one}} {{c2::two}}"),
                String::new(),
            ],
            tags: Vec::new(),
        })
        .unwrap();
    assert_eq!(ids.len(), 2);

    collection.remove_card(ids[0]).unwrap();

    assert!(collection.card(ids[0]).unwrap().is_none());
    assert!(collection.card(ids[1]).unwrap().is_some());
    let card = collection.card(ids[1]).unwrap().unwrap();
    assert!(collection.note(card.note_id).unwrap().is_some());
}

#[test]
fn update_note_rejects_cloze_edits_that_change_the_card_set() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let model = collection
        .ensure_model(ranki_model::StockModelKind::Cloze)
        .unwrap();
    let ids = collection
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec![
                String::from("{{c1::one}} {{c2::two}}"),
                String::new(),
            ],
            tags: Vec::new(),
        })
        .unwrap();
    let card = collection.card(ids[0]).unwrap().unwrap();
    let mut note = collection.note(card.note_id).unwrap().unwrap();
    note.fields = vec![String::from("{{c1::one}}"), String::new()];

    assert!(collection.update_note(&note, 1).is_err());
    assert_eq!(
        collection.note(note.id).unwrap().unwrap().fields,
        vec![String::from("{{c1::one}} {{c2::two}}"), String::new()]
    );
}

fn has_index(collection: &Collection, name: &str) -> bool {
    let count: i64 = collection
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .unwrap();
    count == 1
}

fn assert_due_indexes(collection: &Collection) {
    for name in [
        "idx_ranki_cards_queue_due",
        "idx_ranki_cards_queue_ord",
        "idx_ranki_cards_new_gather",
        "idx_ranki_cards_count",
    ] {
        assert!(has_index(collection, name), "missing index {name}");
    }
}

fn plan_steps(
    collection: &Collection,
    sql: &str,
    parameters: &[i64],
) -> Vec<String> {
    let mut statement = collection
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let rows = statement
        .query_map(rusqlite::params_from_iter(parameters), |row| {
            row.get::<_, String>(3)
        })
        .unwrap();
    rows.map(|row| row.unwrap()).collect()
}

#[test]
fn open_creates_the_card_count_index() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let collection = Collection::create(&path).unwrap();
    assert!(has_index(&collection, "idx_ranki_cards_count"));
    drop(collection);

    let collection = Collection::open(&path).unwrap();
    assert!(has_index(&collection, "idx_ranki_cards_count"));
}

#[test]
fn open_adds_the_card_count_index_to_older_collections() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let collection = Collection::create(&path).unwrap();
    collection
        .conn
        .execute_batch("DROP INDEX idx_ranki_cards_count")
        .unwrap();
    assert!(!has_index(&collection, "idx_ranki_cards_count"));
    drop(collection);

    let collection = Collection::open(&path).unwrap();
    assert_due_indexes(&collection);
}

#[test]
fn count_queries_read_the_card_count_index() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let other = collection.create_deck("Other").unwrap();
    for (fields, deck_id) in [
        (["first", "one"], 1),
        (["second", "two"], 1),
        (["third", "three"], other.id),
    ] {
        collection
            .add_note(&NewNote {
                model_id: 1,
                deck_id,
                fields: fields.iter().map(|value| (*value).into()).collect(),
                tags: Vec::new(),
            })
            .unwrap();
    }
    let now = super::anki::now_secs().unwrap();
    assert_eq!(collection.stats(None, now).unwrap().new_cards, 3);
    assert_eq!(collection.due_forecast(7, now).unwrap().len(), 7);
    assert_eq!(collection.deck_stats(now).unwrap().len(), 2);

    let stats = plan_steps(
        &collection,
        &super::store::stats_sql("", ""),
        &[i64::MAX, i64::MAX],
    );
    assert!(
        stats
            .iter()
            .any(|step| step.contains("idx_ranki_cards_count")),
        "{stats:?}"
    );
    let filtered = plan_steps(
        &collection,
        &super::store::stats_sql(
            &format!("AND {} IN (?3)", super::HOME_DECK_SQL),
            &format!("WHERE {} IN (?3)", super::HOME_DECK_SQL),
        ),
        &[i64::MAX, i64::MAX, 1],
    );
    assert!(
        filtered
            .iter()
            .any(|step| step.contains("idx_ranki_cards_count")),
        "{filtered:?}"
    );
    let forecast = plan_steps(
        &collection,
        &super::store::due_forecast_sql(),
        &[i64::MAX, i64::MAX, i64::MAX],
    );
    assert!(
        forecast
            .iter()
            .any(|step| step.contains("idx_ranki_cards_count")),
        "{forecast:?}"
    );
}

#[test]
fn find_cards_page_returns_requested_page_in_id_order() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let mut ids = Vec::new();
    for index in 0..5 {
        ids.extend(
            collection
                .add_note(&NewNote {
                    model_id: 1,
                    deck_id: 1,
                    fields: vec![
                        format!("paged {index}"),
                        String::from("back"),
                    ],
                    tags: Vec::new(),
                })
                .unwrap(),
        );
    }
    ids.sort_unstable();

    let first = collection.find_cards_page("paged", 2, 0).unwrap();
    let second = collection.find_cards_page("paged", 2, 2).unwrap();

    assert_eq!(first.as_slice(), &ids[..2]);
    assert_eq!(second.as_slice(), &ids[2..4]);
}

#[test]
fn open_recreates_due_indexes_before_due_cards() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let collection = Collection::create(&path).unwrap();
    assert_due_indexes(&collection);

    collection
        .conn
        .execute_batch(
            "DROP INDEX IF EXISTS idx_ranki_cards_queue_due; \
             DROP INDEX IF EXISTS idx_ranki_cards_queue_ord",
        )
        .unwrap();
    drop(collection);

    let collection = Collection::open(&path).unwrap();
    assert_due_indexes(&collection);
    assert_eq!(
        collection
            .due_cards(None, 10, super::anki::now_secs().unwrap())
            .unwrap(),
        Vec::new()
    );
}

#[test]
fn note_deck_id_reads_a_card_and_handles_a_missing_note() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let deck = collection.create_deck("Other").unwrap();
    let cards = collection
        .add_note(&NewNote {
            model_id: 1,
            deck_id: deck.id,
            fields: vec![String::from("front"), String::from("back")],
            tags: Vec::new(),
        })
        .unwrap();
    let note_id = collection.card(cards[0]).unwrap().unwrap().note_id;

    assert_eq!(collection.note_deck_id(note_id).unwrap(), Some(deck.id));
    assert_eq!(collection.note_deck_id(i64::MAX).unwrap(), None);
}
