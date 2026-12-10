//! Tag management: usage counts, renames, removal and registration.
#![expect(clippy::expect_used, reason = "test fixtures panic when setup fails")]

use proptest::prelude::*;
use proptest::string::string_regex;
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
fn tag_counts_show_how_many_notes_carry_each_tag() {
    let (_dir, store) = fixture();
    assert_eq!(
        counts(&store),
        [
            (String::from("food"), 1),
            (String::from("spanish"), 2),
            (String::from("verbs"), 1),
        ]
    );
}

#[test]
fn registering_a_tag_makes_it_available_before_a_note_uses_it() {
    let (_dir, mut store) = fixture();
    let stored = store.register_tag("  travel  ").expect("register");
    assert_eq!(stored, "travel");
    assert_eq!(
        counts(&store)
            .into_iter()
            .find(|(name, _)| name == "travel"),
        Some((String::from("travel"), 0))
    );
    assert!(store.register_tag("   ").is_err());
}

#[test]
fn registering_a_tag_the_collection_holds_is_refused() {
    let (_dir, mut store) = fixture();
    store.register_tag("Español").expect("register");
    assert!(store.register_tag("spanish").is_err());
    assert!(
        store.register_tag("SPANISH").is_err(),
        "the stored spelling is matched without case"
    );
    assert!(
        store.register_tag("ESPAÑOL").is_err(),
        "the fold is not ASCII only"
    );
    assert!(
        store.register_tag("verbs").is_err(),
        "a tag on a note counts"
    );
    assert!(
        store.register_tag("travel spanish").is_err(),
        "every name a field holds is checked, and a new one beside a held \
         one stores nothing"
    );
    assert_eq!(counts(&store).len(), 4, "nothing new is stored");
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

#[test]
fn removing_a_tag_clears_it_from_every_note() {
    let (_dir, mut store) = fixture();
    let changed = store.remove_tag("spanish").expect("remove");
    assert_eq!(changed, 2);
    assert_eq!(
        counts(&store),
        [(String::from("food"), 1), (String::from("verbs"), 1),]
    );
}

#[test]
fn a_renamed_tag_stays_on_its_notes() {
    let (_dir, mut store) = fixture();
    store.rename_tag("spanish", "espanol").expect("rename");
    let found = store.find_cards("tag:espanol").expect("search");
    assert_eq!(found.len(), 2);
    assert_eq!(
        store.find_cards("tag:spanish").expect("search"),
        [] as [i64; 0]
    );
}

/// Writes one note carrying `tags`.
fn note_with(store: &mut Collection, front: &str, tags: &[&str]) {
    store
        .add_note(&NewNote {
            model_id: 1,
            deck_id: 1,
            fields: vec![front.to_owned(), String::new()],
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        })
        .expect("note");
}

#[test]
fn renaming_a_parent_tag_renames_the_tags_under_it() {
    let (_dir, mut store) = fixture();
    note_with(&mut store, "nested", &["a", "a::x", "a::x::y", "ab"]);

    let changed = store.rename_tag("a", "b").expect("rename");

    assert_eq!(changed, 1, "only the nested note changes");
    assert_eq!(
        counts(&store),
        [
            (String::from("ab"), 1),
            (String::from("b"), 1),
            (String::from("b::x"), 1),
            (String::from("b::x::y"), 1),
            (String::from("food"), 1),
            (String::from("spanish"), 2),
            (String::from("verbs"), 1),
        ],
        "the children follow and a name that only starts the same stays"
    );
    let nested = store.find_cards("tag:b::x::y").expect("search");
    assert_eq!(nested.len(), 1, "the deep child is searchable");
}

#[test]
fn removing_a_parent_tag_removes_the_tags_under_it() {
    let (_dir, mut store) = fixture();
    note_with(&mut store, "nested", &["a", "a::x", "a::x::y", "ab"]);

    let changed = store.remove_tag("a").expect("remove");

    assert_eq!(changed, 1, "only the nested note changes");
    assert_eq!(
        counts(&store),
        [
            (String::from("ab"), 1),
            (String::from("food"), 1),
            (String::from("spanish"), 2),
            (String::from("verbs"), 1),
        ],
        "the subtree leaves the registry too"
    );
}

#[test]
fn removing_several_tags_clears_them_in_one_pass() {
    let (_dir, mut store) = fixture();
    note_with(&mut store, "nested", &["a", "a::x", "b"]);

    let changed = store
        .remove_tags(&[
            String::from("a"),
            String::from("b"),
            String::from("missing"),
        ])
        .expect("remove");

    assert_eq!(changed, 1, "a note with two removed tags changes once");
    assert_eq!(
        counts(&store),
        [
            (String::from("food"), 1),
            (String::from("spanish"), 2),
            (String::from("verbs"), 1),
        ],
        "every removed root leaves the registry"
    );
    assert_eq!(store.remove_tags(&[]).expect("nothing"), 0);
}

#[test]
fn editing_the_same_note_twice_counts_once() {
    let (_dir, mut store) = fixture();
    let card = store.find_cards("").expect("find")[0];
    let note_id = store.card(card).expect("card").expect("card").note_id;

    let changed = store
        .edit_note_tags(&[note_id, note_id], &[String::from("extra")], &[])
        .expect("edit");

    assert_eq!(changed, 1, "a repeated note is one note");
    let note = store.note(note_id).expect("note").expect("exists");
    assert_eq!(note.tags, ["extra", "spanish", "verbs"]);
}

#[test]
fn removing_unused_tags_drops_only_the_names_no_note_carries() {
    let (_dir, mut store) = fixture();
    store.register_tag("travel").expect("register");

    assert_eq!(
        store.unused_tags().expect("unused"),
        [String::from("travel")],
        "the read names the tag the delete drops"
    );

    let removed = store.remove_unused_tags().expect("remove unused");

    assert_eq!(removed, 1, "only travel carries no notes");
    assert_eq!(
        counts(&store),
        [
            (String::from("food"), 1),
            (String::from("spanish"), 2),
            (String::from("verbs"), 1),
        ],
        "the tags on notes stay"
    );
}

#[test]
fn a_parent_tag_stays_while_a_note_carries_a_tag_under_it() {
    let (_dir, mut store) = fixture();
    note_with(&mut store, "nested", &["a::b"]);
    store.register_tag("a").expect("register");

    let removed = store.remove_unused_tags().expect("remove unused");

    assert_eq!(removed, 0, "the child keeps its parent");
    assert!(
        counts(&store)
            .iter()
            .any(|(name, notes)| name == "a" && *notes == 0),
        "the parent stays with no notes of its own"
    );
}

// 0f0ddca9: a held name refuses every case-folded spelling, including a
// non-ASCII one, and stores nothing beside it.
proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn held_tag_names_refuse_every_folded_spelling(
        (base, mask) in (
            string_regex("[a-mñ]{2,8}").unwrap(),
            any::<u32>(),
        )
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("tags.anki2");
        let mut store = Collection::create(&path).expect("create");
        store.register_tag(&base).expect("register base");

        let mutant: String = base
            .chars()
            .enumerate()
            .map(|(index, c)| {
                if mask & (1_u32 << (index % 31)) != 0 {
                    c.to_uppercase().collect::<String>()
                } else {
                    c.to_lowercase().collect::<String>()
                }
            })
            .collect();
        prop_assert!(
            store.register_tag(&mutant).is_err(),
            "{mutant} folded onto {base}"
        );
        prop_assert!(
            store.register_tag(&format!("travel {mutant}")).is_err(),
            "travel beside {mutant} was stored"
        );
        let names: Vec<String> = store
            .tag_counts()
            .expect("counts")
            .into_iter()
            .map(|usage| usage.name)
            .collect();
        prop_assert_eq!(names, vec![base.clone()]);
        prop_assert!(store.register_tag("travel").is_ok());
    }
}
