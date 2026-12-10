#![expect(clippy::expect_used, reason = "test setup panics on failure")]
//! Filtered deck behaviour: gathering, ordering, preview and emptying.

use std::path::Path;
use std::path::PathBuf;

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

/// The columns that decide whether a card is in a filtered deck.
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
