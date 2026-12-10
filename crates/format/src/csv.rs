//! Reading note files stored as comma, semicolon, or tab separated text.
//!
//! The first record is the header row. A file becomes notes only after its
//! columns are mapped onto every field of a note type.

use std::iter::Peekable;
use std::mem;
use std::str;
use std::str::Chars;

use crate::FormatError;

/// The separators Ranki recognizes, in the order it tries them.
const DELIMITERS: [char; 3] = [',', ';', '\t'];

/// A parsed note file: the header row and the records under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Csv {
    pub delimiter: char,
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Csv {
    /// The label a mapping control shows for one column.
    ///
    /// `1. Front` when the header names the column, `Column 1` when it does
    /// not.
    #[must_use]
    pub fn column_label(&self, index: usize) -> String {
        let number = index.saturating_add(1);
        let named = self
            .header
            .get(index)
            .map(|name| name.trim())
            .filter(|name| !name.is_empty());
        named.map_or_else(
            || format!("Column {number}"),
            |name| format!("{number}. {name}"),
        )
    }
}

/// Parses a note file, reading its first record as the header row.
///
/// Lines above the header that start with `#` are Anki's plain-text notes
/// annotations and are skipped, and a `#separator:` line chooses the
/// separator. The record after them is always the header, so a file exported
/// without one loses its first note to the header and shows that in the
/// preview.
///
/// # Errors
///
/// Returns an error when the file is not UTF-8 text, is empty, or leaves a
/// quoted field open.
pub fn parse(bytes: &[u8]) -> Result<Csv, FormatError> {
    let decoded = str::from_utf8(bytes)
        .map_err(|_| FormatError::new("the file is not UTF-8 text"))?;
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(decoded);
    let (body, named) = annotations(text);
    let delimiter = named.unwrap_or_else(|| detect_delimiter(body));
    let mut records = split(body, delimiter)?.into_iter();
    let Some(header) = records.next() else {
        return Err(FormatError::new("the file has no rows"));
    };
    Ok(Csv {
        delimiter,
        header,
        rows: records.collect(),
    })
}

/// Drops the `#` annotation lines above the header and reports the separator
/// a `#separator:` line names.
fn annotations(text: &str) -> (&str, Option<char>) {
    let mut body = text;
    let mut named = None;
    while let Some(line) = body.strip_prefix('#') {
        let (text, rest) = line.split_once('\n').unwrap_or((line, ""));
        if let Some(name) = text.trim_end().strip_prefix("separator:") {
            named = separator_named(name.trim());
        }
        body = rest;
    }
    (body, named)
}

fn separator_named(name: &str) -> Option<char> {
    match name {
        "tab" => Some('\t'),
        "semicolon" => Some(';'),
        "comma" => Some(','),
        "space" => Some(' '),
        "pipe" => Some('|'),
        _ => None,
    }
}

/// The separator used by the first record, preferring the one that appears
/// most often outside quotes. Blank records above the header are skipped, the
/// way [`split`] skips them.
fn detect_delimiter(text: &str) -> char {
    let first = text.trim_start_matches(['\r', '\n']);
    let mut best = (',', 0usize);
    for delimiter in DELIMITERS {
        let count = count_unquoted(first, delimiter);
        if count > best.1 {
            best = (delimiter, count);
        }
    }
    best.0
}

/// Counts `delimiter` outside quoted fields up to the first record break.
///
/// A run of quotes toggles like a single one, so an escaped quote inside a
/// quoted field leaves the count where the surrounding field put it.
fn count_unquoted(text: &str, delimiter: char) -> usize {
    let mut count = 0usize;
    let mut quoted = false;
    for character in text.chars() {
        match character {
            '"' => quoted = !quoted,
            '\r' | '\n' if !quoted => break,
            other if !quoted && other == delimiter => {
                count = count.saturating_add(1);
            }
            _ => {}
        }
    }
    count
}

/// Splits the file into records. Blank records are dropped, quoted fields keep
/// their separators and line breaks, and a doubled quote is one quote.
fn split(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, FormatError> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if quoted {
            quoted = push_quoted(character, &mut chars, &mut field);
            continue;
        }
        match character {
            '"' if field.is_empty() => quoted = true,
            other if other == delimiter => {
                record.push(mem::take(&mut field));
            }
            '\r' => {
                skip_line_feed(&mut chars);
                end_record(&mut records, &mut record, &mut field);
            }
            '\n' => end_record(&mut records, &mut record, &mut field),
            other => field.push(other),
        }
    }
    if quoted {
        return Err(FormatError::new(
            "a quoted field is not closed at the end of the file",
        ));
    }
    if !field.is_empty() || !record.is_empty() {
        end_record(&mut records, &mut record, &mut field);
    }
    Ok(records)
}

/// Handles one character inside a quoted field. Returns whether the field is
/// still quoted.
fn push_quoted(
    character: char,
    chars: &mut Peekable<Chars<'_>>,
    field: &mut String,
) -> bool {
    match character {
        '"' if chars.peek() == Some(&'"') => {
            let _ = chars.next();
            field.push('"');
            true
        }
        '"' => false,
        '\r' => {
            skip_line_feed(chars);
            field.push('\n');
            true
        }
        other => {
            field.push(other);
            true
        }
    }
}

fn skip_line_feed(chars: &mut Peekable<Chars<'_>>) {
    if chars.peek() == Some(&'\n') {
        let _ = chars.next();
    }
}

/// Closes the field in hand and stores the record unless it is blank.
fn end_record(
    records: &mut Vec<Vec<String>>,
    record: &mut Vec<String>,
    field: &mut String,
) {
    record.push(mem::take(field));
    let blank = record.iter().all(|value| value.trim().is_empty());
    let taken = mem::take(record);
    if !blank {
        records.push(taken);
    }
}

/// The column each note-type field starts on: the header with the same name,
/// otherwise the field's own position.
#[must_use]
pub fn initial_mapping(
    header: &[String],
    fields: &[String],
) -> Vec<Option<usize>> {
    fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let named = header.iter().position(|name| {
                name.trim().eq_ignore_ascii_case(field.trim())
            });
            named.or_else(|| header.get(index).map(|_| index))
        })
        .collect()
}

/// Checks that every note-type field maps to its own column of the file.
///
/// # Errors
///
/// Returns an error naming the fields that have no column or the fields that
/// share one.
pub fn validate_mapping(
    fields: &[String],
    mapping: &[Option<usize>],
    columns: usize,
) -> Result<(), FormatError> {
    let mut missing: Vec<&str> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let column = mapping.get(index).copied().flatten();
        if column.is_none_or(|taken| taken >= columns) {
            missing.push(field.as_str());
        }
    }
    if let Some((first, rest)) = missing.split_first() {
        let names = rest.iter().fold((*first).to_owned(), |names, name| {
            format!("{names}, {name}")
        });
        let columns_name = if columns == 1 { "column" } else { "columns" };
        return Err(FormatError::new(format!(
            "the file has {columns} {columns_name}, which cannot fill {names}. Add the missing columns or choose another note type"
        )));
    }
    let mut used: Vec<(usize, &str)> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let Some(column) = mapping.get(index).copied().flatten() else {
            continue;
        };
        if let Some((_, other)) =
            used.iter().find(|(taken, _)| *taken == column)
        {
            return Err(FormatError::new(format!(
                "{} and {field} both use column {}. Give each field its own column",
                other,
                column.saturating_add(1)
            )));
        }
        used.push((column, field.as_str()));
    }
    Ok(())
}

/// One record's values in note-type field order. A row that stops short of a
/// mapped column leaves that field empty.
#[must_use]
pub fn row_fields(row: &[String], mapping: &[Option<usize>]) -> Vec<String> {
    mapping
        .iter()
        .map(|column| {
            column
                .and_then(|taken| row.get(taken))
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

#[cfg(test)]
mod tests {

    // CSV reading and column mapping, generalized from the quoted-field and
    // short-row example cases above.
}
