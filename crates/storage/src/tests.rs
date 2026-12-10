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
