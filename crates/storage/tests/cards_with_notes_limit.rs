use ranki_model::Store as _;
use ranki_storage::Collection;

#[test]
fn cards_with_notes_accepts_more_ids_than_sqlite_binds_at_once() {
    let directory = tempfile::tempdir().unwrap();
    let store = Collection::create(&directory.path().join("c.anki2")).unwrap();
    let ids: Vec<i64> = (1..=40_000).collect();
    let loaded = store.cards_with_notes(&ids).unwrap();
    assert_eq!(loaded, [] as [(ranki_model::Card, ranki_model::Note); 0]);
}
