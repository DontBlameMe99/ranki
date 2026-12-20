use ranki_model::NewNote;
use ranki_model::Store;

use super::Collection;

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

#[test]
fn read_caches_follow_collection_writes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collection.anki2");
    let mut collection = Collection::create(&path).unwrap();
    let now = collection.collection_created().unwrap();
    assert_eq!(collection.find_cards("alpha").unwrap().len(), 0);
    assert_eq!(collection.stats(None, now).unwrap().total_cards, 0);
    assert_eq!(
        collection
            .due_cards(ranki_model::DueCardsQuery::all(10), now)
            .unwrap()
            .len(),
        0
    );
    let deck_count = collection.deck_list().unwrap().len();
    let model_count = collection.model_list().unwrap().len();

    collection
        .add_note(&NewNote {
            model_id: ranki_model::DEFAULT_MODEL_ID,
            deck_id: ranki_model::DEFAULT_DECK_ID,
            fields: vec!["alpha".to_owned(), "back".to_owned()],
            tags: Vec::new(),
        })
        .unwrap();
    assert_eq!(collection.find_cards("alpha").unwrap().len(), 1);
    assert_eq!(collection.stats(None, now).unwrap().total_cards, 1);
    assert_eq!(
        collection
            .due_cards(ranki_model::DueCardsQuery::all(10), now)
            .unwrap()
            .len(),
        1
    );
    collection.create_deck("Cache deck").unwrap();
    assert_eq!(collection.deck_list().unwrap().len(), deck_count + 1);
    let mut model = collection.model_list().unwrap().remove(0);
    model.name.push_str(" cache");
    collection.update_model(&model).unwrap();
    let models = collection.model_list().unwrap();
    assert!(models.iter().any(|current| current.name == model.name));
    assert_eq!(models.len(), model_count);

    collection
        .add_note(&NewNote {
            model_id: ranki_model::DEFAULT_MODEL_ID,
            deck_id: ranki_model::DEFAULT_DECK_ID,
            fields: vec!["beta".to_owned(), "back".to_owned()],
            tags: Vec::new(),
        })
        .unwrap();
    assert_eq!(collection.find_cards("beta").unwrap().len(), 1);
    assert_eq!(collection.find_cards("alpha").unwrap().len(), 1);
}
