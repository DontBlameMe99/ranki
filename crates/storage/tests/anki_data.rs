//! Note type edits on a collection real Anki wrote.
//!
//! `fixtures/anki-26.09-custom.anki2` comes from Anki 26.09.5: a stock Basic
//! note type, a custom "Vocab" type cloned from Basic with an added `Extra`
//! field, one Vocab note tagged `spanish` and `verbs`, and one Basic note. It
//! keeps note types in the schema-18 tables, the layout writing Anki itself
//! uses.
#![expect(clippy::expect_used, reason = "test fixtures panic when setup fails")]

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use ranki_model::CardTemplate;
use ranki_model::NoteModel;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_storage::Collection;
use tempfile::TempDir;

const FIXTURE: &str = "tests/fixtures/anki-26.09-custom.anki2";

fn copy() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("collection.anki2");
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE), &path)
        .expect("copy fixture");
    (dir, path)
}

fn vocab(store: &Collection) -> NoteModel {
    store
        .models()
        .expect("models")
        .into_iter()
        .find(|model| model.name == "Vocab")
        .expect("the fixture's custom note type")
}

fn vocab_note(store: &Collection) -> i64 {
    let card = store
        .browse_cards("hola")
        .expect("search")
        .into_iter()
        .next()
        .expect("the fixture's note")
        .card_id;
    store.card(card).expect("card").expect("exists").note_id
}

#[test]
fn an_anki_written_custom_note_type_reads_with_its_fields_and_template() {
    let (_dir, path) = copy();
    let store = Collection::open(&path).expect("open");
    let model = vocab(&store);
    assert_eq!(model.fields, ["Front", "Back", "Extra"]);
    assert_eq!(model.templates.len(), 1);
    assert_eq!(model.templates[0].name, "Card 1");
    assert_eq!(model.original_stock_kind, Some(1), "cloned from Basic");
    assert!(model.css.contains("font-family"), "the styling survives");

    let note = store
        .note(vocab_note(&store))
        .expect("note")
        .expect("exists");
    assert_eq!(note.fields, ["hola", "hello", "greeting"]);
    assert_eq!(note.tags, ["spanish", "verbs"]);
    assert_eq!(store.browse_cards("hola").expect("search").len(), 1);
}

#[test]
fn editing_an_anki_written_note_type_keeps_its_notes_whole() {
    let (_dir, path) = copy();
    let mut store = Collection::open(&path).expect("open");
    let note_id = vocab_note(&store);

    let mut edited = vocab(&store);
    edited.fields.push(String::from("Example"));
    store.update_model(&edited).expect("add field");
    assert_eq!(
        store.note(note_id).expect("note").expect("exists").fields,
        ["hola", "hello", "greeting", ""]
    );

    let mut edited = vocab(&store);
    edited.fields[2] = String::from("Details");
    store.update_model(&edited).expect("rename field");
    let renamed = vocab(&store);
    assert_eq!(renamed.fields, ["Front", "Back", "Details", "Example"]);
    assert!(
        renamed.templates[0].answer_format.contains("{{Details}}"),
        "the template follows the rename: {}",
        renamed.templates[0].answer_format
    );
    assert_eq!(
        store.note(note_id).expect("note").expect("exists").fields,
        ["hola", "hello", "greeting", ""],
        "a rename moves no note text"
    );

    let mut edited = vocab(&store);
    edited.templates.push(CardTemplate {
        name: String::from("Card 2"),
        question_format: String::from("{{Back}}"),
        answer_format: String::from("{{Front}}"),
        ord: 1,
    });
    edited.template_ordinals.push(1);
    store.update_model(&edited).expect("add card template");
    assert_eq!(
        store.browse_cards("hola").expect("search").len(),
        2,
        "the new template makes a card"
    );

    let mut edited = vocab(&store);
    edited.templates.truncate(1);
    edited.template_ordinals.truncate(1);
    store.update_model(&edited).expect("remove card template");
    assert_eq!(
        store.browse_cards("hola").expect("search").len(),
        1,
        "the removed template takes its card"
    );
}

#[test]
fn creating_and_deleting_a_note_type_leaves_anki_rows_consistent() {
    let (_dir, path) = copy();
    let mut store = Collection::open(&path).expect("open");
    let mut draft = StockModelKind::Basic.definition();
    draft.name = String::from("Offline");
    draft.original_stock_kind = None;
    let created = store.create_model(&draft).expect("create");
    assert!(created.id > 0);
    assert_eq!(store.models().expect("models").len(), 8);

    store.remove_model(created.id).expect("remove");
    let models = store.models().expect("models");
    assert_eq!(models.len(), 7);
    assert!(!models.iter().any(|model| model.name == "Offline"));
}
