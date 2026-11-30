//! Stdout and JSON rendering shared by the command families.

use ranki_math::FieldError;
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

pub fn math_error_json(errors: &[FieldError]) -> Value {
    json!({
        "error": "invalid math",
        "fields": errors
            .iter()
            .map(|error| json!({"field": error.field, "message": &error.message}))
            .collect::<Vec<_>>()
    })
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
        let model = models
            .iter()
            .find(|model| model.id == note.model_id)
            .ok_or_else(|| {
                CliError::Message(format!("model not found: {}", note.model_id))
            })?;
        let fields = model
            .fields
            .iter()
            .zip(&note.fields)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let question = note.fields.first().cloned().unwrap_or_default();
        details.insert(card.id, FieldDetails { fields, question });
    }
    Ok(details)
}

pub fn card_json(
    card_id: Id,
    schedule: Option<(Id, i64)>,
    details: Option<&FieldDetails>,
) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("card_id".to_owned(), json!(card_id));
    if let Some((deck_id, due)) = schedule {
        object.insert("deck_id".to_owned(), json!(deck_id));
        object.insert("due".to_owned(), json!(due));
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

pub fn print_fields(details: Option<&FieldDetails>) -> CliResult<()> {
    if let Some(loaded) = details {
        for (name, value) in &loaded.fields {
            write_line(format_args!("field\t{name}\t{value}"))?;
        }
    }
    Ok(())
}

pub fn emit_status(json: bool, value: &Value, text: &str) -> CliResult<()> {
    if json {
        write_json(value)
    } else {
        write_line(format_args!("{text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::FieldDetails;
    use super::card_json;
    use crate::commands::models::model_json;

    #[test]
    fn json_lines_escape_text_and_keep_read_command_shapes() {
        let tricky = "quote \" slash \\ tab \t newline \n control \u{1}";
        let details = FieldDetails {
            fields: vec![("Front".to_owned(), tricky.to_owned())],
            question: tricky.to_owned(),
        };
        let card = card_json(9, Some((2, 42)), Some(&details));
        let line = serde_json::to_string(&card).unwrap();
        for escaped in ["\\\"", "\\\\", "\\t", "\\n", "\\u0001"] {
            assert!(line.contains(escaped), "{line}");
        }
        let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["fields"]["Front"], tricky);
        assert_eq!(parsed["question"], tricky);

        let model = ranki_model::NoteModel {
            name: "Basic".to_owned(),
            fields: vec!["Front".to_owned(), "Back".to_owned()],
            templates: vec![ranki_model::CardTemplate {
                name: "Card 1".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            model_json("1", &model),
            serde_json::json!({
                "id": "1",
                "name": "Basic",
                "fields": ["Front", "Back"],
                "templates": ["Card 1"],
            })
        );
    }
}
