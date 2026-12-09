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
        .map(|text| (text, false))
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
        if !css {
            names.extend(latex_media_names(&text));
        }
    }
    Ok(ReferenceIndex::new(&names))
}

/// Matches package media names against the references collected from notes.
///
/// References are folded once so each media name needs a fixed number of

#[derive(Debug, Default)]
pub struct ReferenceIndex {
    folded: HashSet<String>,
    sanitized: HashSet<String>,
}

impl ReferenceIndex {
    fn new(references: &[String]) -> Self {
        let folded = references
            .iter()
            .map(|reference| reference.to_ascii_lowercase())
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
        let encoded = percent_encode(name);
        let encoded_normalized = percent_encode(&normalized);
        [
            name,
            normalized.as_str(),
            lowercase.as_str(),
            encoded.as_str(),
            encoded_normalized.as_str(),
        ]
        .iter()
        .any(|variant| self.folded.contains(&variant.to_ascii_lowercase()))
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

#[cfg(test)]
mod tests {
    use super::ReferenceIndex;
    use super::is_remote_reference;
    use super::percent_encode;
    use super::sanitize_filename;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the legacy scan is kept intact for the differential test"
    )]
    fn legacy_names_match(name: &str, references: &[String]) -> bool {
        let normalized = sanitize_filename(name);
        let lowercase = normalized.to_lowercase();
        let variants = [
            name,
            normalized.as_str(),
            lowercase.as_str(),
            &percent_encode(name),
            &percent_encode(&normalized),
        ];
        let variant_matches = |reference: &str| {
            variants.iter().any(|variant| {
                reference == *variant || reference.eq_ignore_ascii_case(variant)
            })
        };
        let sanitized_matches = |reference: &str| {
            !is_remote_reference(reference)
                && sanitize_filename(reference) == normalized
        };
        references.iter().any(|reference| {
            variant_matches(reference) || sanitized_matches(reference)
        })
    }

    #[test]
    fn index_matches_percent_encoded_aliases() {
        let references =
            strings(&["my%20photo.png", "pic%3Aa.png", "My%20Photo.PNG"]);
        let index = ReferenceIndex::new(&references);
        assert!(index.contains("my photo.png"));
        assert!(index.contains("pic:a.png"));
        assert!(index.contains("MY%20PHOTO.PNG"));
        assert!(!index.contains("unrelated.png"));
    }

    #[test]
    fn index_preserves_ascii_and_unicode_case_behavior() {
        let ascii = ReferenceIndex::new(&strings(&["PIC.png"]));
        assert!(ascii.contains("pic.png"));
        assert!(ascii.contains("Pic.PNG"));

        let unicode_lower = ReferenceIndex::new(&strings(&["café.png"]));
        assert!(unicode_lower.contains("CAFÉ.PNG"));

        let unicode_distinct = ReferenceIndex::new(&strings(&["straße.png"]));
        assert!(!unicode_distinct.contains("STRASSE.PNG"));
        let dotted = ReferenceIndex::new(&strings(&["i.png"]));
        assert!(!dotted.contains("İ.png"));
    }

    #[test]
    fn index_matches_sanitized_names() {
        let index = ReferenceIndex::new(&strings(&["café.png", "ab.png"]));
        assert!(index.contains("cafe\u{301}.png"));
        assert!(index.contains("a:b.png"));

        let reverse =
            ReferenceIndex::new(&strings(&["cafe\u{301}.png", "a:b.png"]));
        assert!(reverse.contains("café.png"));
        assert!(reverse.contains("ab.png"));
    }

    #[test]
    fn index_ignores_sanitization_for_remote_references() {
        let index = ReferenceIndex::new(&strings(&[
            "https://example.com/a:b.png",
            "//cdn.example.com/a:b.png",
            "DATA:image/png;base64,abc",
            "blob:media",
        ]));
        assert!(!index.contains("ab.png"));
        assert!(!index.contains("abc"));

        let exact =
            ReferenceIndex::new(&strings(&["HTTPS://EXAMPLE.COM/A:B.PNG"]));
        assert!(exact.contains("https://example.com/a:b.png"));
    }

    #[test]
    fn index_handles_duplicate_names_and_references() {
        let index = ReferenceIndex::new(&strings(&[
            "dup.png",
            "dup.png",
            "DUP.PNG",
            "other.png",
        ]));
        let names = strings(&["dup.png", "dup.png", "missing.png", "dup.png"]);
        let matched: Vec<&str> = names
            .iter()
            .filter(|name| index.contains(name))
            .map(String::as_str)
            .collect();
        assert_eq!(matched, ["dup.png", "dup.png", "dup.png"]);
    }

    #[test]
    fn index_agrees_with_scanning_every_reference() {
        let names = strings(&[
            "pic.png",
            "PIC.PNG",
            "my photo.png",
            "my%20photo.png",
            "cafe\u{301}.png",
            "café.png",
            "a:b.png",
            "ab.png",
            "https://example.com/a:b.png",
            "İ.png",
            "i.png",
            "STRASSE.png",
            "straße.png",
            "dup.png",
        ]);
        let references = strings(&[
            "pic.png",
            "PIC.PNG",
            "my%20photo.png",
            "my photo.png",
            "café.png",
            "cafe\u{301}.png",
            "ab.png",
            "a:b.png",
            "https://example.com/a:b.png",
            "//cdn.example.com/pic.png",
            "data:image/png;base64,abc",
            "BLOB:abc",
            "i.png",
            "İ.png",
            "straße.png",
            "STRASSE.png",
            "dup.png",
            "dup.png",
        ]);
        let index = ReferenceIndex::new(&references);
        for name in &names {
            assert_eq!(
                index.contains(name),
                legacy_names_match(name, &references),
                "{name}"
            );
        }
    }
}
