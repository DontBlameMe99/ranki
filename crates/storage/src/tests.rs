//! Unit tests for the collection store operations.

use ranki_model::NewNote;
use ranki_model::Store;

use super::Collection;

#[cfg(unix)]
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
fn note_deck_move_cleans_up_filtered_guest_and_keeps_other_original_due() {
    use crate::anki::now_secs;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    collection
        .add_note(&NewNote {
            model_id: ranki_model::DEFAULT_MODEL_ID,
            deck_id: ranki_model::DEFAULT_DECK_ID,
            fields: vec!["front".to_owned(), "back".to_owned()],
            tags: Vec::new(),
        })
        .unwrap();
    let card_id = collection.find_cards("").unwrap()[0];
    let home = collection.create_deck("Home").unwrap();
    let target = collection.create_deck("Target").unwrap();

    let mut card = collection.card(card_id).unwrap().unwrap();
    card.original_deck_id = home.id;
    card.card_type = ranki_model::CardType::Learning;
    card.queue = ranki_model::CardQueue::Preview;
    card.due = 7;
    card.original_due = 4_321;
    collection.update_card(&card, now_secs().unwrap()).unwrap();
    let note = collection.note(card.note_id).unwrap().unwrap();
    collection.update_note(&note, target.id).unwrap();

    let moved = collection.card(card_id).unwrap().unwrap();
    assert_eq!(moved.deck_id, target.id);
    assert_eq!(moved.due, 4_321);
    assert_eq!(moved.original_due, 0);
    assert_eq!(moved.original_deck_id, 0);
    assert_eq!(moved.queue, ranki_model::CardQueue::DayLearning);

    let mut card = moved;
    card.queue = ranki_model::CardQueue::New;
    card.due = 99;
    card.original_due = 555;
    collection.update_card(&card, now_secs().unwrap()).unwrap();
    let note = collection.note(card.note_id).unwrap().unwrap();
    collection.update_note(&note, home.id).unwrap();

    let kept = collection.card(card_id).unwrap().unwrap();
    assert_eq!(kept.deck_id, home.id);
    assert_eq!(kept.due, 99);
    assert_eq!(kept.original_due, 555);
    assert_eq!(kept.original_deck_id, 0);
}
