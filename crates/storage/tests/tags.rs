//! Tag management: usage counts, renames, removal and registration.
#![expect(clippy::expect_used, reason = "test fixtures panic when setup fails")]

use ranki_model::NewNote;
use ranki_model::Store;
use ranki_storage::Collection;
use tempfile::TempDir;

fn fixture() -> (TempDir, Collection) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tags.anki2");
    let mut store = Collection::create(&path).expect("create");
    store
        .ensure_model(ranki_model::StockModelKind::Basic)
        .expect("model");
    for (front, tags) in [
        ("one", vec!["spanish", "verbs"]),
        ("two", vec!["spanish"]),
        ("three", vec!["food"]),
    ] {
        store
            .add_note(&NewNote {
                model_id: 1,
                deck_id: 1,
                fields: vec![front.to_owned(), String::new()],
                tags: tags.into_iter().map(str::to_owned).collect(),
            })
            .expect("note");
    }
    (dir, store)
}

fn counts(store: &Collection) -> Vec<(String, usize)> {
    store
        .tag_counts()
        .expect("counts")
        .into_iter()
        .map(|usage| (usage.name, usage.notes))
        .collect()
}

#[test]
fn renaming_a_tag_moves_every_note_and_merges_into_an_existing_name() {
    let (_dir, mut store) = fixture();
    let changed = store.rename_tag("verbs", "grammar").expect("rename");
    assert_eq!(changed, 1);
    assert_eq!(
        counts(&store),
        [
            (String::from("food"), 1),
            (String::from("grammar"), 1),
            (String::from("spanish"), 2),
        ]
    );

    let merged = store.rename_tag("grammar", "spanish").expect("merge");
    assert_eq!(merged, 1);
    assert_eq!(
        counts(&store),
        [(String::from("food"), 1), (String::from("spanish"), 2),],
        "the merged tag leaves one entry on each note"
    );
}

// 0f0ddca9: a held name refuses every case-folded spelling, including a
// non-ASCII one, and stores nothing beside it.
