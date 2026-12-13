#![expect(clippy::expect_used, reason = "test fixtures panic when setup fails")]
//! Card-type compatibility tests for decoded note types and card generation.

use std::path::PathBuf;

use ranki_model::NewNote;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_storage::Collection;
use tempfile::TempDir;

fn fixture() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("collection.anki2");
    Collection::create(&path).expect("create");
    (dir, path)
}

fn ordinals(store: &Collection, ids: &[i64]) -> Vec<u16> {
    let mut values = ids
        .iter()
        .map(|id| store.card(*id).expect("card").expect("exists").ordinal)
        .collect::<Vec<_>>();
    values.sort_unstable();
    values
}

#[test]
fn editing_a_note_with_legacy_conditional_cards_preserves_them() {
    let (_dir, path) = fixture();
    let mut store = Collection::open(&path).expect("open");
    let model = store
        .ensure_model(StockModelKind::BasicOptionalReversed)
        .expect("model");
    let ids = store
        .add_note(&NewNote {
            model_id: model.id,
            deck_id: 1,
            fields: vec![
                "front".to_owned(),
                "back".to_owned(),
                "yes".to_owned(),
            ],
            tags: Vec::new(),
        })
        .expect("add note");
    assert_eq!(ordinals(&store, &ids), [0, 1]);
    let note_id = store.card(ids[0]).expect("card").expect("exists").note_id;
    let mut note = store.note(note_id).expect("note").expect("exists");
    note.fields[2].clear();
    store
        .update_note_checked(&note, None, None)
        .expect("edit keeps legacy card rows");
    assert_eq!(ordinals(&store, &ids), [0, 1]);
}
