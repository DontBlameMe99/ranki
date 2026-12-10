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
    /// The `#` directives the file declared above its data.
    pub directives: Directives,
    /// False when a `#columns:` directive named the columns or the importer
    /// found no header row, so the first record is data.
    pub has_header: bool,
}

/// Anki text file directives for one note file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the two flags record independent directive facts"
)]
pub struct Directives {
    /// `#html:` value. `Some(false)` means field text arrives as written and
    /// is escaped on the way in. `Some(true)` means the text is HTML as
    /// written. `None` keeps today's plain handling.
    pub html: Option<bool>,
    /// `#tags:` values applied to every imported note.
    pub tags: Vec<String>,
    /// `#deck:` name applied to every imported note.
    pub deck: Option<String>,
    /// `#notetype:` name applied to every imported note.
    pub notetype: Option<String>,
    /// Zero-based column index from a `#deck column:` directive.
    pub deck_column: Option<usize>,
    /// Zero-based column index from a `#notetype column:` directive.
    pub notetype_column: Option<usize>,
    /// Zero-based column whose whitespace separated values tag each row,
    /// from a `#tags column:` directive or a `tags` header name.
    pub tags_column: Option<usize>,
    /// True when `tags_column` came from a header name rather than a
    /// `#tags column:` directive. A headerless reread drops it.
    pub header_tags_column: bool,
    /// True when a `#columns:` directive named the columns.
    pub named_columns: bool,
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

/// Parses a note file, reading its first record as the header row unless a
/// `#columns:` directive names the columns.
///
/// Lines above the header that start with `#` are Anki's plain-text notes
/// annotations. The ones Ranki honors are `#separator:`, `#html:`,
/// `#tags:`, `#deck:`, `#notetype:`, `#columns:`, and the `#deck column:`,
/// `#notetype column:`, and `#tags column:` forms with one-based numbers.
/// With `#html:false` the field text arrives as written and is escaped, so
/// angle brackets display literally. With `#columns:` the first record is
/// data, not a header.
///
/// # Errors
///
/// Returns an error when the file is not UTF-8 text, is empty, or leaves a
/// quoted field open.
pub fn parse(bytes: &[u8]) -> Result<Csv, FormatError> {
    let decoded = str::from_utf8(bytes)
        .map_err(|_| FormatError::new("the file is not UTF-8 text"))?;
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(decoded);
    let (body, mut directives, named, columns) = annotations(text);
    let delimiter = named.unwrap_or_else(|| detect_delimiter(body));
    let mut records = split(body, delimiter)?.into_iter();
    let (header, mut rows, has_header) = if let Some(raw_columns) = columns {
        directives.named_columns = true;
        (
            split_columns(&raw_columns, delimiter),
            records.collect::<Vec<_>>(),
            false,
        )
    } else {
        let Some(header) = records.next() else {
            return Err(FormatError::new("the file has no rows"));
        };
        (header, records.collect::<Vec<_>>(), true)
    };
    if rows.is_empty() && header.is_empty() {
        return Err(FormatError::new("the file has no rows"));
    }
    if directives.tags_column.is_none() {
        directives.tags_column = header
            .iter()
            .position(|name| name.trim().eq_ignore_ascii_case("tags"));
        directives.header_tags_column = directives.tags_column.is_some();
    }
    if directives.html == Some(false) {
        for field in rows.iter_mut().flatten() {
            escape_plain_text(field);
        }
    }
    Ok(Csv {
        delimiter,
        header,
        rows,
        directives,
        has_header,
    })
}

/// Escapes plain text the way Anki does for a `#html:false` file, so angle
/// brackets and ampersands display as written instead of reading as markup.
pub fn escape_plain_text(field: &mut String) {
    if field.contains(['<', '>', '&']) {
        *field = field
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
    }
}

/// Drops the `#` annotation lines above the header and reports the separator
/// a `#separator:` line names.
#[expect(
    clippy::type_complexity,
    reason = "the annotation pass returns body, directives, and two options"
)]
fn annotations(text: &str) -> (&str, Directives, Option<char>, Option<String>) {
    let mut body = text;
    let mut directives = Directives::default();
    let mut named = None;
    let mut columns = None;
    while let Some(line) = body.strip_prefix('#') {
        let (text, rest) = line.split_once('\n').unwrap_or((line, ""));
        let trimmed = text.trim_end().trim_end_matches('\r');
        apply_directive(trimmed, &mut directives, &mut named, &mut columns);
        body = rest;
    }
    (body, directives, named, columns)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one directive updates the shared parse state"
)]
fn apply_directive(
    text: &str,
    directives: &mut Directives,
    named: &mut Option<char>,
    columns: &mut Option<String>,
) {
    let Some((raw_key, raw_value)) = text.split_once(':') else {
        return;
    };
    let key = raw_key.trim().to_ascii_lowercase();
    let value = raw_value.trim();
    match key.as_str() {
        "separator" => *named = separator_named(value),
        "html" => {
            directives.html = match value.to_ascii_lowercase().as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        }
        "tags" => {
            directives.tags =
                value.split_whitespace().map(str::to_owned).collect();
        }
        "tags column" => {
            directives.tags_column = column_directive(value);
        }
        "deck" => {
            if !value.is_empty() {
                directives.deck = Some(value.to_owned());
            }
        }
        "deck column" => {
            directives.deck_column = column_directive(value);
        }
        "notetype" => {
            if !value.is_empty() {
                directives.notetype = Some(value.to_owned());
            }
        }
        "notetype column" => {
            directives.notetype_column = column_directive(value);
        }
        "columns" => {
            *columns = Some(value.to_owned());
        }
        _ => {}
    }
}

/// Column directives count from one, the way Anki writes them.
fn column_directive(value: &str) -> Option<usize> {
    value
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|one_based| one_based.checked_sub(1))
}

/// Splits a `#columns:` value on the file separator, falling back to the
/// separators the value actually uses.
fn split_columns(raw: &str, delimiter: char) -> Vec<String> {
    let candidates = [delimiter, ',', ';', '|', '\t'];
    let separator = candidates
        .iter()
        .copied()
        .find(|candidate| raw.contains(*candidate))
        .unwrap_or(delimiter);
    let parts: Vec<&str> = if separator == ' ' {
        raw.split_whitespace().collect()
    } else {
        raw.split(separator).collect()
    };
    parts
        .into_iter()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect()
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

/// One field written back out: quoted when it holds the delimiter, a quote,
/// or a line break, with inner quotes doubled. The reader in this module
/// takes that shape back apart.
#[must_use]
pub(crate) fn escape_field(field: &str, delimiter: char) -> String {
    let needs_quotes = field.contains(delimiter)
        || field.contains('"')
        || field.contains(['\n', '\r']);
    if !needs_quotes {
        return field.to_owned();
    }
    let mut escaped = String::with_capacity(field.len().saturating_add(2));
    escaped.push('"');
    for character in field.chars() {
        if character == '"' {
            escaped.push('"');
        }
        escaped.push(character);
    }
    escaped.push('"');
    escaped
}

/// The tags one record lands with: the file tags plus its tags column,
/// without repeats.
#[must_use]
pub fn row_tags(csv: &Csv, row: &[String]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    let mut push = |tag: &str| {
        if !tag.is_empty()
            && !tags.iter().any(|taken| taken.eq_ignore_ascii_case(tag))
        {
            tags.push(tag.to_owned());
        }
    };
    for tag in &csv.directives.tags {
        push(tag);
    }
    if let Some(column) = csv.directives.tags_column
        && let Some(cell) = row.get(column)
    {
        for tag in cell.split_whitespace() {
            push(tag);
        }
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::parse;
    use super::row_tags;

    #[test]
    fn directives_name_the_file_and_its_columns() {
        let csv = parse(
            b"#separator:tab\n#html:false\n#tags:spanish verbs\n#deck column:3\n#notetype:Basic\nFront\tBack\tDeck\nuno\tone\tSpanish\n",
        )
        .unwrap();
        assert_eq!(csv.delimiter, '\t');
        assert_eq!(csv.directives.html, Some(false));
        assert_eq!(csv.directives.tags, ["spanish", "verbs"]);
        assert_eq!(csv.directives.notetype.as_deref(), Some("Basic"));
        assert_eq!(csv.directives.deck_column, Some(2));
        assert!(csv.has_header);
        assert_eq!(csv.rows, [["uno", "one", "Spanish"]]);
        assert_eq!(row_tags(&csv, &csv.rows[0]), ["spanish", "verbs"]);
    }

    #[test]
    fn html_false_escapes_field_text() {
        let csv =
            parse(b"#html:false\nFront,Back\n<b>x</b> & y,plain\n").unwrap();
        assert_eq!(csv.rows[0][0], "&lt;b&gt;x&lt;/b&gt; &amp; y");
        assert_eq!(csv.rows[0][1], "plain");
    }

    #[test]
    fn columns_directive_makes_the_first_row_data() {
        let csv = parse(
            b"#separator:tab\n#columns:Front\tBack\nuno\tone\ndos\ttwo\n",
        )
        .unwrap();
        assert!(!csv.has_header);
        assert_eq!(csv.header, ["Front", "Back"]);
        assert_eq!(csv.rows.len(), 2);
        assert_eq!(csv.rows[0], ["uno", "one"]);
        let piped =
            parse(b"#separator:pipe\n#columns:Front|Back\nuno|one\n").unwrap();
        assert_eq!(piped.header, ["Front", "Back"]);
        assert!(piped.directives.named_columns);
    }

    #[test]
    fn a_tags_header_names_the_tags_column() {
        let csv = parse(b"Front,Back,Tags\nuno,one,spanish verbs\n").unwrap();
        assert_eq!(csv.directives.tags_column, Some(2));
        assert_eq!(row_tags(&csv, &csv.rows[0]), ["spanish", "verbs"]);
    }
}
