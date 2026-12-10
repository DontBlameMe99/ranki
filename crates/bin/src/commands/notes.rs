//! Note creation, in-place editing, and deletion.

use std::path::Path;

use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_model::NewNote;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::cli::ModelRef;
use crate::commands::decks::resolve_deck;
use crate::commands::models::resolve_model;
use crate::commands::shared::prune_media;
use crate::output::emit_status;
use crate::output::math_error_json;
use crate::output::write_json;
use crate::output::write_line;

#[expect(
    clippy::too_many_arguments,
    reason = "conversion takes syntax, fields, loaded state, and output mode"
)]
pub fn convert_math_fields(
    syntax: MathSyntax,
    fields: &[String],
    loaded: &[ranki_math::LoadedField],
    json: bool,
) -> CliResult<Vec<String>> {
    ranki_math::to_storage(syntax, fields, loaded).map_err(|errors| {
        if json {
            let _ = write_json(&math_error_json(&errors));
        }
        let messages = errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        CliError::Message(format!("invalid math: {messages}"))
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "note construction takes the model, deck, fields, and tags"
)]
fn build_note(
    collection: &mut Collection,
    model: &ModelRef,
    deck: &DeckRef,
    fields: Vec<String>,
    tags: Vec<String>,
) -> CliResult<NewNote> {
    let model_id = resolve_model(collection, model)?;
    let deck_id = resolve_deck(collection, deck)?;
    let model = collection
        .models()?
        .into_iter()
        .find(|entry| entry.id == model_id)
        .ok_or_else(|| {
            CliError::Message(format!("model not found: {model_id}"))
        })?;
    if fields.len() != model.fields.len() {
        return Err(CliError::Message(format!(
            "{} fields for {}; expected {} in order: {}",
            fields.len(),
            model.name,
            model.fields.len(),
            model.fields.join(", ")
        )));
    }
    Ok(NewNote {
        model_id,
        deck_id,
        fields,
        tags,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "the note command takes the model, deck, fields, and output switches"
)]
pub fn add_note(
    collection: &mut Collection,
    model: &ModelRef,
    deck: &DeckRef,
    fields: Vec<String>,
    tags: Vec<String>,
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    let mut note = build_note(collection, model, deck, fields, tags)?;
    note.fields = convert_math_fields(math_syntax, &note.fields, &[], json)?;
    for id in collection.add_note(&note)? {
        write_line(format_args!("{id}"))?;
    }
    Ok(())
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "clearing tags and JSON output are independent switches"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "editing maps one argument per note-edit option"
)]
pub fn print_note_edit(
    collection: &mut Collection,
    note_id: Id,
    fields: &[String],
    tags: Vec<String>,
    clear_tags: bool,
    deck: Option<&DeckRef>,
    expected_modified: Option<i64>,
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    let mut note = collection.note(note_id)?.ok_or_else(|| {
        CliError::Message(format!("note not found: {note_id}"))
    })?;
    validate_note_edit(collection, &note, fields, expected_modified)?;
    if !fields.is_empty() {
        let loaded = ranki_math::to_editor(math_syntax, &note.fields);
        note.fields = convert_math_fields(math_syntax, fields, &loaded, json)?;
    }
    if clear_tags {
        note.tags.clear();
    } else if !tags.is_empty() {
        note.tags = tags;
    }
    let deck_id = deck
        .as_ref()
        .map(|selected| resolve_deck(collection, selected))
        .transpose()?;
    collection.update_note_checked(&note, deck_id, expected_modified)?;
    let modified = collection
        .note(note_id)?
        .map(|saved| saved.modified)
        .ok_or_else(|| {
            CliError::Message(format!("note not found: {note_id}"))
        })?;
    write_line(format_args!("edited\t{note_id}\t{modified}"))?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "editing validation reads the note's model, fields, and version"
)]
fn validate_note_edit(
    collection: &Collection,
    note: &ranki_model::Note,
    fields: &[String],
    expected_modified: Option<i64>,
) -> CliResult<()> {
    if expected_modified.is_some_and(|expected| expected != note.modified) {
        return Err(CliError::Message(String::from(
            "note changed; read it again",
        )));
    }
    let Some(model) = collection
        .models()?
        .into_iter()
        .find(|model| model.id == note.model_id)
    else {
        return Err(CliError::Message(format!(
            "model not found: {}",
            note.model_id
        )));
    };
    if !fields.is_empty() && fields.len() != model.fields.len() {
        return Err(CliError::Message(format!(
            "{} fields for {}; expected {} in order: {}",
            fields.len(),
            model.name,
            model.fields.len(),
            model.fields.join(", ")
        )));
    }
    if fields.first().is_some_and(|field| field.trim().is_empty()) {
        return Err(CliError::Message(String::from(
            "first field must not be empty",
        )));
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "a delete needs its note, the media folder, and the output mode"
)]
pub fn delete_note(
    collection: &mut Collection,
    note_id: Id,
    media_dir: &Path,
    json: bool,
) -> CliResult<()> {
    let Some(note) = collection.note(note_id)? else {
        return Err(CliError::Message(format!("note not found: {note_id}")));
    };
    if collection.card_ids_for_note(note_id)?.is_empty() {
        return Err(CliError::Message(format!("note has no cards: {note_id}")));
    }
    collection.remove_note(note_id)?;
    prune_media(collection, media_dir, &note.fields);
    emit_status(
        json,
        &json!({"action": "note-delete", "note_id": note_id}),
        &format!("deleted-note\t{note_id}"),
    )
}

#[cfg(test)]
mod tests {
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    use ranki_storage::Collection;

    use super::delete_note;

    #[test]
    fn note_delete_removes_only_the_requested_note() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        let mut store = Collection::create(&path).unwrap();
        let target = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["target".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap()[0];
        let kept = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["kept".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap()[0];
        let target_note = store.card(target).unwrap().unwrap().note_id;
        let kept_note = store.card(kept).unwrap().unwrap().note_id;

        delete_note(&mut store, target_note, &media_dir, true).unwrap();

        assert!(store.card(target).unwrap().is_none());
        assert!(store.note(target_note).unwrap().is_none());
        assert!(store.card(kept).unwrap().is_some());
        assert!(store.note(kept_note).unwrap().is_some());
    }

    #[test]
    fn note_delete_removes_every_card_of_a_multi_card_note() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        let mut store = Collection::create(&path).unwrap();
        let model = store
            .ensure_model(ranki_model::StockModelKind::BasicAndReversed)
            .unwrap();
        let target_ids = store
            .add_note(&NewNote {
                model_id: model.id,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["target".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        assert_eq!(target_ids.len(), 2);
        let kept_ids = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["kept".to_owned(), "answer".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let target_note = store.card(target_ids[0]).unwrap().unwrap().note_id;
        let kept_note = store.card(kept_ids[0]).unwrap().unwrap().note_id;

        delete_note(&mut store, target_note, &media_dir, true).unwrap();

        for id in target_ids {
            assert!(store.card(id).unwrap().is_none());
        }
        assert!(store.note(target_note).unwrap().is_none());
        assert_eq!(store.card_ids_for_note(kept_note).unwrap(), kept_ids);
        assert!(store.note(kept_note).unwrap().is_some());
    }
}
