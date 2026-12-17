use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::io::Write;

use crate::CliError;
use crate::CliResult;
use crate::store::find_model_by_id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
}

impl OutputFormat {
    pub fn emit_status(self, value: &Value, text: &str) -> CliResult<()> {
        match self {
            Self::Json => write_json(value),
            Self::Text => write_line(format_args!("{text}")),
        }
    }
}

pub fn write_line(args: fmt::Arguments<'_>) -> CliResult<()> {
    writeln!(io::stdout().lock(), "{args}")?;
    Ok(())
}

pub fn write_stdout(text: &str) -> CliResult<()> {
    write!(io::stdout().lock(), "{text}")?;
    Ok(())
}

pub fn write_json(value: &Value) -> CliResult<()> {
    let text = serde_json::to_string(value)?;
    write_line(format_args!("{text}"))
}

pub fn model_field_pairs(
    model: &ranki_model::NoteModel,
    note: &ranki_model::Note,
) -> Vec<(String, String)> {
    model
        .fields
        .iter()
        .zip(&note.fields)
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

pub fn model_fields_map(
    model: &ranki_model::NoteModel,
    note: &ranki_model::Note,
) -> serde_json::Map<String, Value> {
    model_field_pairs(model, note)
        .into_iter()
        .map(|(name, value)| (name, json!(value)))
        .collect()
}

pub struct FieldDetails {
    fields: Vec<(String, String)>,
    question: String,
}

pub fn field_details(
    collection: &Collection,
    ids: &[Id],
) -> CliResult<HashMap<Id, FieldDetails>> {
    let models = collection.models()?;
    let mut details = HashMap::new();
    for (card, note) in collection.cards_with_notes(ids)? {
        let model =
            find_model_by_id(&models, note.model_id).ok_or_else(|| {
                CliError::Message(format!("model not found: {}", note.model_id))
            })?;
        let fields = model_field_pairs(model, &note);
        let question = note.fields.first().cloned().unwrap_or_default();
        details.insert(card.id, FieldDetails { fields, question });
    }
    Ok(details)
}

pub fn card_json(
    card_id: Id,
    schedule: Option<(Id, i64, ranki_model::CardQueue)>,
    details: Option<&FieldDetails>,
) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("card_id".to_owned(), json!(card_id));
    if let Some((deck_id, due, queue)) = schedule {
        object.insert("deck_id".to_owned(), json!(deck_id));
        object.insert("due".to_owned(), json!(due));
        object.insert("queue".to_owned(), json!(queue_name(queue)));
    }
    if let Some(loaded) = details {
        let fields = loaded
            .fields
            .iter()
            .map(|(name, value)| (name.clone(), json!(value)))
            .collect::<serde_json::Map<String, Value>>();
        object.insert("fields".to_owned(), Value::Object(fields));
        object.insert("question".to_owned(), json!(loaded.question));
    }
    Value::Object(object)
}

const fn queue_name(queue: ranki_model::CardQueue) -> &'static str {
    match queue {
        ranki_model::CardQueue::New => "new",
        ranki_model::CardQueue::Learning => "learning",
        ranki_model::CardQueue::Review => "review",
        ranki_model::CardQueue::DayLearning => "day_learning",
        ranki_model::CardQueue::Suspended => "suspended",
        ranki_model::CardQueue::Buried => "buried",
        ranki_model::CardQueue::ManuallyBuried => "manually_buried",
        ranki_model::CardQueue::Preview => "preview",
    }
}

pub fn print_fields(details: Option<&FieldDetails>) -> CliResult<()> {
    if let Some(loaded) = details {
        for (name, value) in &loaded.fields {
            write_line(format_args!("field\t{name}\t{value}"))?;
        }
    }
    Ok(())
}
