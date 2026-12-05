#![expect(clippy::expect_used, reason = "test setup panics on failure")]
//! Filtered deck behaviour: gathering, ordering, preview and emptying.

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
use ranki_storage::ReopeningCollection;
use rusqlite::Connection;
use tempfile::TempDir;

fn fixture() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("collection.anki2");
    Collection::create(&path).expect("create");
    (directory, path)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        .try_into()
        .expect("timestamp")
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

#[test]
fn a_filtered_deck_keeps_the_counts_its_queue_serves() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    for index in 0..30 {
        let _ = note(&mut store, home.id, &format!("q{index}"));
    }
    let (deck_id, count) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 100, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    assert_eq!(count, 30);
    let now = now_secs();
    let stats = store
        .deck_stats(now)
        .expect("deck stats")
        .into_iter()
        .find(|(id, _)| *id == deck_id)
        .map(|(_, stats)| stats)
        .expect("filtered deck entry");
    assert_eq!(
        stats.new_cards, 30,
        "filtered decks ignore the daily new limit"
    );
    assert_eq!(
        store.due_cards(Some(deck_id), 100, now).expect("due").len(),
        30,
        "the count matches what the filtered queue serves"
    );
}

#[test]
fn build_skips_suspended_buried_and_cards_in_another_filtered_deck() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let plain = note(&mut store, home.id, "plain")[0];
    let suspended = note(&mut store, home.id, "suspended")[0];
    let buried = note(&mut store, home.id, "buried")[0];
    {
        let conn = Connection::open(&path).expect("write");
        conn.execute("UPDATE cards SET queue = -1 WHERE id = ?1", [suspended])
            .expect("suspend");
        conn.execute("UPDATE cards SET queue = -2 WHERE id = ?1", [buried])
            .expect("bury");
    }

    let (first, count) = store
        .create_filtered_deck(
            "First",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("first");
    assert_eq!(count, 1);
    assert_eq!(card_state(&path, plain).deck, first);

    let (second, count) = store
        .create_filtered_deck(
            "Second",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            true,
        )
        .expect("second");
    assert_eq!(count, 0, "the only due card is already in another deck");
    assert_eq!(card_state(&path, plain).deck, first);
    let _ = second;
}

#[test]
fn the_limit_and_the_order_decide_which_cards_come_in() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let first = note(&mut store, home.id, "first")[0];
    let second = note(&mut store, home.id, "second")[0];
    let third = note(&mut store, home.id, "third")[0];
    let third_before = card_state(&path, third);

    let (_, count) = store
        .create_filtered_deck(
            "Two",
            &definition(vec![term("", 2, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    assert_eq!(count, 2);
    assert_eq!(card_state(&path, first).due, -100_000);
    assert_eq!(card_state(&path, second).due, -99_999);
    assert_eq!(
        card_state(&path, third),
        third_before,
        "the card past the limit stays in its home deck"
    );
}

#[test]
fn a_second_term_gathers_from_what_the_first_left() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    for front in ["a", "b", "c", "d"] {
        note(&mut store, home.id, front);
    }
    let (_, count) = store
        .create_filtered_deck(
            "Two terms",
            &definition(vec![
                term("", 1, FilteredOrder::Added),
                term("", 2, FilteredOrder::Added),
            ]),
            false,
        )
        .expect("create");
    assert_eq!(count, 3, "the second term skips cards already gathered");
}

#[test]
fn preview_mode_flips_every_card_to_review() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let card_id = note(&mut store, home.id, "one")[0];
    let mut preview = definition(vec![term("", 10, FilteredOrder::Added)]);
    preview.reschedule = false;

    store
        .create_filtered_deck("Preview", &preview, false)
        .expect("create");
    let state = card_state(&path, card_id);
    assert_eq!(state.card_type, 0, "the card keeps its type");
    assert_eq!(state.queue, 2, "and studies as a review");
    assert_eq!(state.due, -100_000);
}

#[test]
fn removing_a_filtered_deck_returns_cards_instead_of_deleting_them() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let card_id = note(&mut store, home.id, "one")[0];
    let before = card_state(&path, card_id);
    let (deck_id, _) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("create");

    store.remove_deck(deck_id).expect("remove");
    assert_eq!(card_state(&path, card_id), before);
    assert!(
        store
            .deck_list()
            .expect("decks")
            .iter()
            .all(|deck| deck.id != deck_id),
        "the deck row is gone"
    );
}

#[test]
fn a_search_that_matches_nothing_leaves_the_collection_alone() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    note(&mut store, home.id, "one");

    let before = store.deck_list().expect("decks").len();
    let error = store
        .create_filtered_deck(
            "Nothing",
            &definition(vec![term("tag:missing", 10, FilteredOrder::Added)]),
            false,
        )
        .expect_err("refused");
    assert!(error.to_string().contains("no cards"), "{error}");
    assert_eq!(store.deck_list().expect("decks").len(), before);
}

#[test]
fn rebuilding_regathers_and_reassigns_positions() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let card_id = note(&mut store, home.id, "one")[0];
    let (deck_id, _) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    store.empty_filtered_deck(deck_id).expect("empty");
    assert_eq!(store.rebuild_filtered_deck(deck_id).expect("rebuild"), 1);
    assert_eq!(card_state(&path, card_id).due, -100_000);
    assert!(store.filtered_deck(deck_id).expect("read").is_some());
}

#[test]
fn updating_a_definition_refills_the_deck() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    note(&mut store, home.id, "one");
    note(&mut store, home.id, "two");
    let (deck_id, count) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 1, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    assert_eq!(count, 1);

    let count = store
        .update_filtered_deck(
            deck_id,
            &definition(vec![term("", 5, FilteredOrder::Added)]),
            false,
        )
        .expect("update");
    assert_eq!(count, 2);
    let stored = store.filtered_deck(deck_id).expect("read").expect("found");
    assert_eq!(stored.terms[0].limit, 5);
}

#[test]
fn the_gui_store_forwards_every_filtered_deck_call() {
    let (_directory, path) = fixture();
    {
        let mut store = Collection::open(&path).expect("open");
        let home = store.create_deck("Home").expect("home");
        note(&mut store, home.id, "one");
        note(&mut store, home.id, "two");
    }

    let mut store = ReopeningCollection::new(&path);
    let (deck_id, count) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("", 5, FilteredOrder::Added)]),
            false,
        )
        .expect("the app's store refused to create a filtered deck");
    assert_eq!(count, 2);
    assert!(
        store.filtered_deck(deck_id).expect("read").is_some(),
        "the app's store cannot see its own filtered deck"
    );
    assert_eq!(store.rebuild_filtered_deck(deck_id).expect("rebuild"), 2);
    assert_eq!(store.empty_filtered_deck(deck_id).expect("empty"), 2);
    assert!(store.filtered_deck(deck_id).expect("read").is_some());
}

#[test]
fn the_gui_store_forwards_the_deck_starting_ease() {
    let (_directory, path) = fixture();
    let deck_id;
    {
        let mut store = Collection::open(&path).expect("open");
        deck_id = store.create_deck("Home").expect("home").id;
        let mut preset = store
            .deck_presets()
            .expect("presets")
            .into_iter()
            .next()
            .expect("a preset");
        preset.initial_ease = 2.15;
        store.write_preset(&preset).expect("write preset");
    }

    let store = ReopeningCollection::new(&path);
    assert_eq!(store.initial_ease(deck_id).expect("read"), Some(2_150));
}

#[test]
fn the_gui_store_forwards_the_load_balancer_setting() {
    let (_directory, path) = fixture();
    let mut store = ReopeningCollection::new(&path);
    assert!(store.load_balancer_enabled().expect("read"));
    store
        .set_load_balancer_enabled(false)
        .expect("the app's store refused the load balancer setting");
    assert!(!store.load_balancer_enabled().expect("read"));
}

#[test]
fn a_blank_search_is_saved_as_deck_star_and_gathers_the_same_cards() {
    let (_directory, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let home = store.create_deck("Home").expect("home");
    let card_id = note(&mut store, home.id, "one")[0];

    let (deck_id, count) = store
        .create_filtered_deck(
            "Cram",
            &definition(vec![term("  ", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("create");
    assert_eq!(count, 1, "deck:* gathers the cards a blank search did");
    assert_eq!(card_state(&path, card_id).deck, deck_id);
    let stored = store.filtered_deck(deck_id).expect("read").expect("found");
    assert_eq!(stored.terms[0].search, "deck:*");

    let count = store
        .update_filtered_deck(
            deck_id,
            &definition(vec![term("", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("update");
    assert_eq!(count, 1);
    let stored = store.filtered_deck(deck_id).expect("read").expect("found");
    assert_eq!(stored.terms[0].search, "deck:*");

    let count = store
        .update_filtered_deck(
            deck_id,
            &definition(vec![term("  one  ", 10, FilteredOrder::Added)]),
            false,
        )
        .expect("update");
    assert_eq!(count, 1, "a padded search still finds its card");
    let stored = store.filtered_deck(deck_id).expect("read").expect("found");
    assert_eq!(stored.terms[0].search, "one", "Anki trims the search");
}
