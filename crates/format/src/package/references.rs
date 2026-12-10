//! The media filenames an incoming package collection refers to.

use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;
use serde_json::Value;

use crate::FormatError;
use crate::error::db_error;
use crate::media::percent_encode;
use crate::media::sanitize_filename;
use crate::text::latex_media_names;
use crate::text::media_reference_names;

type TextRef = (String, bool);

fn collection_text(
    connection: &Connection,
) -> Result<Vec<TextRef>, FormatError> {
    let mut statement = connection
        .prepare("SELECT flds FROM notes")
        .map_err(db_error("cannot read package notes"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(db_error("cannot read package notes"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error("cannot read package notes"))?;
    drop(statement);
    let mut result = rows
        .into_iter()
        .map(|text| (text, true))
        .collect::<Vec<_>>();
    result.extend(model_text(connection)?.into_iter().map(|text| (text, true)));
    Ok(result)
}

pub fn collection_reference_index(
    connection: &Connection,
) -> Result<ReferenceIndex, FormatError> {
    let mut names = Vec::new();
    for (text, css) in collection_text(connection)? {
        names.extend(media_reference_names(&text, css));
        names.extend(latex_media_names(&text));
    }
    Ok(ReferenceIndex::new(&names))
}

#[derive(Debug, Default)]
pub struct ReferenceIndex {
    folded: HashSet<String>,
    sanitized: HashSet<String>,
}

/// The name a percent-encoded, unnormalized reference matches on disk:
/// decoded, then sanitized the way file names are.
fn decoded_name(reference: &str) -> String {
    sanitize_filename(
        &percent_encoding::percent_decode_str(reference).decode_utf8_lossy(),
    )
}

impl ReferenceIndex {
    fn new(references: &[String]) -> Self {
        // Folded holds both spellings a reference can take on disk, the raw
        // one lowercased and the decoded sanitized one, so a probe in either
        // form matches.
        let folded = references
            .iter()
            .flat_map(|reference| {
                [
                    reference.to_lowercase(),
                    decoded_name(reference).to_lowercase(),
                ]
            })
            .collect();
        let sanitized = references
            .iter()
            .filter(|reference| !is_remote_reference(reference))
            .map(|reference| sanitize_filename(reference))
            .collect();
        Self { folded, sanitized }
    }

    pub fn contains(&self, name: &str) -> bool {
        let normalized = sanitize_filename(name);
        if self.sanitized.contains(&normalized) {
            return true;
        }
        let lowercase = normalized.to_lowercase();
        let decoded = decoded_name(name);
        let encoded = percent_encode(name);
        let encoded_normalized = percent_encode(&normalized);
        [
            name,
            normalized.as_str(),
            lowercase.as_str(),
            decoded.as_str(),
            encoded.as_str(),
            encoded_normalized.as_str(),
        ]
        .iter()
        .any(|variant| self.folded.contains(&variant.to_lowercase()))
    }

    /// The referenced file names, sanitized the way files on disk are named.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        // A reference can appear raw and percent-encoded. Both name the same
        // file on disk, so the encoded form decodes back to the raw name.
        let mut names: HashSet<String> = self
            .sanitized
            .iter()
            .map(|name| decoded_name(name))
            .collect();
        let mut sorted: Vec<String> = names.drain().collect();
        sorted.sort();
        sorted
    }
}

pub fn is_remote_reference(reference: &str) -> bool {
    let lowercase = reference.to_ascii_lowercase();
    reference.contains("://")
        || reference.starts_with("//")
        || lowercase.starts_with("data:")
        || lowercase.starts_with("blob:")
}

#[expect(
    clippy::excessive_nesting,
    reason = "legacy models have a fixed nested shape"
)]
fn model_text(connection: &Connection) -> Result<Vec<String>, FormatError> {
    let raw_models: Option<String> = connection
        .query_row("SELECT models FROM col WHERE id = 1", [], |row| row.get(0))
        .optional()
        .map_err(db_error("cannot read note types"))?;
    let Some(stored) = raw_models.filter(|value| !value.trim().is_empty())
    else {
        return Ok(table_model_text(connection).unwrap_or_default());
    };
    if stored.trim() == "{}" {
        return Ok(table_model_text(connection).unwrap_or_default());
    }
    let mut texts = Vec::new();
    if let Ok(Value::Object(models)) = serde_json::from_str::<Value>(&stored) {
        for model in models.values() {
            if let Some(css) = model.get("css").and_then(Value::as_str) {
                texts.push(css.to_owned());
            }
            if let Some(templates) =
                model.get("tmpls").and_then(Value::as_array)
            {
                for template in templates {
                    for key in ["qfmt", "afmt", "bqfmt", "bafmt"] {
                        if let Some(text) =
                            template.get(key).and_then(Value::as_str)
                        {
                            texts.push(text.to_owned());
                        }
                    }
                }
            }
        }
    }
    Ok(texts)
}

fn table_model_text(
    connection: &Connection,
) -> Result<Vec<String>, FormatError> {
    let mut has_tables = true;
    for table in ["notetypes", "fields", "templates"] {
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                params![table],
                |row| row.get(0),
            )
            .map_err(db_error("cannot inspect note type tables"))?;
        has_tables &= exists;
    }
    if !has_tables {
        return Ok(Vec::new());
    }
    let models =
        ranki_storage::models_from_tables_with_prefix(connection, "main")
            .map_err(|error| {
                FormatError::with_source(
                    "cannot read exported note types",
                    error,
                )
            })?;
    let mut texts = Vec::new();
    for model in models {
        texts.push(model.css);
        for template in model.templates {
            texts.push(template.question_format);
            texts.push(template.answer_format);
        }
    }
    Ok(texts)
}
