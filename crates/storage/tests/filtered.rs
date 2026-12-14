#![expect(clippy::expect_used, reason = "test setup panics on failure")]

use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use ranki_model::NewNote;
use ranki_model::Store;
use ranki_storage::Collection;
use rusqlite::Connection;
use tempfile::TempDir;

fn fixture() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("collection.anki2");
    Collection::create(&path).expect("create");
    (directory, path)
}

fn note(store: &mut Collection, deck_id: Id, front: &str) -> Vec<Id> {
    store
        .add_note(&NewNote {
            model_id: 1,
            deck_id,
            fields: vec![front.to_owned(), String::from("back")],
            tags: Vec::new(),
        })
        .expect("note")
}

#[expect(clippy::missing_const_for_fn, reason = "a Vec is not const")]
fn definition(terms: Vec<FilteredSearchTerm>) -> FilteredDeck {
    FilteredDeck {
        reschedule: true,
        terms,
        preview_again_secs: 60,
        preview_hard_secs: 600,
        preview_good_secs: 0,
        unknown_fields: Vec::new(),
    }
}

fn term(search: &str, limit: u32, order: FilteredOrder) -> FilteredSearchTerm {
    FilteredSearchTerm {
        search: search.to_owned(),
        limit,
        order,
    }
}

#[derive(Debug, PartialEq)]
struct CardState {
    deck: Id,
    card_type: i64,
    queue: i64,
    due: i64,
    odue: i64,
    odid: Id,
}

fn card_state(path: &Path, card_id: Id) -> CardState {
    let conn = Connection::open(path).expect("open");
    conn.query_row(
        "SELECT did, type, queue, due, odue, odid FROM cards WHERE id = ?1",
        [card_id],
        |row| {
            Ok(CardState {
                deck: row.get(0)?,
                card_type: row.get(1)?,
                queue: row.get(2)?,
                due: row.get(3)?,
                odue: row.get(4)?,
                odid: row.get(5)?,
            })
        },
    )
    .expect("card state")
}

#[test]
fn build_moves_cards_and_emptying_restores_them() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let cards = note(&mut store, home.id, "one");
    let card_id = cards[0];
    let before = card_state(&path, card_id);

    let (deck_id, count) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    assert_eq!(count, 1);
    let inside = card_state(&path, card_id);
    assert_eq!(inside.deck, deck_id);
    assert_eq!(inside.odid, home.id);
    assert_eq!(inside.odue, before.due);
    assert_eq!(inside.due, -100_000);
    assert_eq!(store.stats(Some(home.id), 0).expect("stats").total_cards, 0);

    assert_eq!(store.empty_filtered_deck(deck_id).expect("empty"), 1);
    assert_eq!(card_state(&path, card_id), before);
    assert_eq!(store.stats(Some(home.id), 0).expect("stats").total_cards, 1);
}

fn now_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs(),
    )
    .expect("timestamp")
}

fn ordered_ids(order: FilteredOrder) -> Vec<usize> {
    let (_directory, path) = fixture();
    let now = now_secs();
    let mut cards = Vec::new();
    {
        let mut store = Collection::open(&path).expect("open");
        let home = store.create_deck("Home").expect("home");
        for front in ["A", "B", "C", "D"] {
            cards.extend(note(&mut store, home.id, front));
        }
        let conn = Connection::open(&path).expect("connection");
        conn.execute(
            "UPDATE col SET crt = ?1 WHERE id = 1",
            [now.saturating_sub(30 * 86_400)],
        )
        .expect("age the collection");
    }
    let store = Collection::open(&path).expect("reopen");
    let today = i64::from(store.timing(now).expect("timing").days_elapsed);
    drop(store);
    let specs = [
        (100.0, 2_i64, -5_i64, 10_i64, 0.9),
        (0.5, 30, -4, 2, 0.7),
        (10.0, 10, -10, 50, 0.99),
    ];
    let conn = Connection::open(&path).expect("connection");
    for (card_id, (stability, last_days, due_offset, interval, retention)) in
        cards.iter().zip(specs)
    {
        let last_secs = now.saturating_sub(last_days.saturating_mul(86_400));
        let last_ms = last_secs.saturating_mul(1_000);
        conn.execute(
            "UPDATE cards SET type = 2, queue = 2, due = ?1, ivl = ?2, \
             data = ?3 WHERE id = ?4",
            rusqlite::params![
                today.saturating_add(due_offset),
                interval,
                format!(
                    r#"{{"s":{stability},"d":5.0,"lrt":{},"dr":{retention},"decay":0.154}}"#,
                    last_secs
                ),
                card_id
            ],
        )
        .expect("seed review card");
        conn.execute(
            "INSERT INTO revlog (id, cid, usn, ease, ivl, lastIvl, factor, time, type) \
             VALUES (?1, ?2, -1, 3, 10, 0, 2500, 100, 0)",
            rusqlite::params![last_ms, card_id],
        )
        .expect("seed review log");
    }
    conn.execute(
        "UPDATE cards SET due = ?1 WHERE id = ?2",
        rusqlite::params![today, cards.get(3).expect("new card")],
    )
    .expect("due today for the new card");
    drop(conn);
    let mut store = Collection::open(&path).expect("reopen");
    store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 10, order)]),
            false,
        )
        .expect("create filtered deck");
    let creation = cards.clone();
    cards.sort_by_key(|card_id| card_state(&path, *card_id).due);
    cards
        .iter()
        .map(|card_id| {
            creation
                .iter()
                .position(|candidate| candidate == card_id)
                .expect("created card")
        })
        .collect::<Vec<usize>>()
}

#[test]
fn retrievability_orders_use_memory_state() {
    assert_eq!(
        ordered_ids(FilteredOrder::RetrievabilityAscending),
        [3, 1, 2, 0]
    );
    assert_eq!(
        ordered_ids(FilteredOrder::RetrievabilityDescending),
        [0, 2, 1, 3]
    );
    assert_eq!(
        ordered_ids(FilteredOrder::RelativeOverdueness),
        [2, 1, 0, 3]
    );
}

#[test]
fn removing_a_home_deck_removes_its_filtered_guests() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let cards = note(&mut store, home.id, "guest");
    let card_id = cards[0];
    let (filtered_id, count) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    assert_eq!(count, 1);
    assert_eq!(card_state(&path, card_id).deck, filtered_id);

    store.remove_deck(home.id).expect("remove home");
    assert!(
        store.card(card_id).expect("card").is_none(),
        "the guest must not be stranded in the filtered deck"
    );
}

#[test]
fn adding_a_note_to_a_filtered_deck_is_rejected() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let (filtered_id, _) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            true,
        )
        .expect("create");
    let note = NewNote {
        model_id: 1,
        deck_id: filtered_id,
        fields: vec!["x".to_owned(), "y".to_owned()],
        tags: Vec::new(),
    };
    assert!(
        !store
            .can_add_note(&note, &ranki_model::AddNoteOptions::default())
            .expect("can add"),
        "canAddNotes must agree with addNote"
    );
    assert!(store.add_note(&note).is_err());
}
