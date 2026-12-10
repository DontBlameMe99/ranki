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
    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;
    use proptest::string::string_regex;
    use std::iter::once;

    use super::initial_mapping;
    use super::parse;
    use super::row_fields;
    use super::validate_mapping;

    fn fields(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn reads_quoted_fields_with_commas_and_embedded_newlines() {
        let csv = parse(b"Front,Back\n\"one, two\",\"line one\nline two\"\n")
            .unwrap();
        assert_eq!(csv.delimiter, ',');
        assert_eq!(csv.header, fields(&["Front", "Back"]));
        assert_eq!(csv.rows, vec![fields(&["one, two", "line one\nline two"])]);
    }

    #[test]
    fn strips_a_byte_order_mark_and_crlf_line_endings() {
        let csv =
            parse("\u{feff}Front,Back\r\none,\"two\r\nthree\"\r\n".as_bytes())
                .unwrap();
        assert_eq!(csv.header, fields(&["Front", "Back"]));
        assert_eq!(csv.rows, vec![fields(&["one", "two\nthree"])]);
    }

    #[test]
    fn keeps_a_doubled_quote_as_one_quote() {
        let csv = parse(b"Front,Back\n\"he said \"\"hi\"\"\",there\n").unwrap();
        assert_eq!(csv.rows, vec![fields(&["he said \"hi\"", "there"])]);
    }

    #[test]
    fn detects_semicolons_and_tabs() {
        let semicolons = parse(b"Front;Back\none;two\n").unwrap();
        assert_eq!(semicolons.delimiter, ';');
        assert_eq!(semicolons.rows, vec![fields(&["one", "two"])]);

        let tabs = parse(b"Front\tBack\none\ttwo\n").unwrap();
        assert_eq!(tabs.delimiter, '\t');
        assert_eq!(tabs.rows, vec![fields(&["one", "two"])]);
    }

    #[test]
    fn blank_records_above_the_header_do_not_hide_the_separator() {
        let csv = parse(b"\n\nFront;Back\nuno;one\n").unwrap();
        assert_eq!(csv.delimiter, ';');
        assert_eq!(csv.header, fields(&["Front", "Back"]));
        assert_eq!(csv.rows, vec![fields(&["uno", "one"])]);
    }

    #[test]
    fn a_separator_inside_quotes_does_not_choose_the_delimiter() {
        let csv = parse(b"Front;Back\n\"one, two\";three\n").unwrap();
        assert_eq!(csv.delimiter, ';');
        assert_eq!(csv.rows, vec![fields(&["one, two", "three"])]);
    }

    #[test]
    fn reads_anki_plain_text_annotations_above_the_header() {
        let csv = parse(
            b"#separator:tab\n#html:true\n#tags column:3\nFront\tBack\nuno\tone\n",
        )
        .unwrap();
        assert_eq!(csv.delimiter, '\t');
        assert_eq!(csv.header, fields(&["Front", "Back"]));
        assert_eq!(csv.rows, vec![fields(&["uno", "one"])]);
        assert_eq!(csv.column_label(2), "Column 3");
    }

    #[test]
    fn a_named_separator_decides_before_the_column_count() {
        let csv =
            parse(b"#separator:semicolon\nFront,Back\none,two\n").unwrap();
        assert_eq!(csv.delimiter, ';');
        assert_eq!(csv.header, fields(&["Front,Back"]));
    }

    #[test]
    fn a_one_column_file_names_one_column() {
        let model = fields(&["Front", "Back"]);
        let error = validate_mapping(&model, &[Some(0), None], 1)
            .err()
            .map(|failure| failure.to_string())
            .unwrap_or_default();
        assert!(error.contains("the file has 1 column,"), "{error}");
    }

    #[test]
    fn drops_blank_records_and_keeps_short_rows() {
        let csv = parse(b"Front,Back\n\none\n").unwrap();
        assert_eq!(csv.rows, vec![fields(&["one"])]);
    }

    #[test]
    fn an_unclosed_quote_is_an_error() {
        let error = parse(b"Front,Back\n\"open,two\n").unwrap_err().to_string();
        assert!(error.contains("quoted field"), "{error}");
    }

    #[test]
    fn an_empty_file_is_an_error() {
        assert!(parse(b"").is_err());
        assert!(parse(b"\n\n").is_err());
    }

    #[test]
    fn column_labels_name_the_header() {
        let csv = parse(b"Front,\none,two\n").unwrap();
        assert_eq!(csv.column_label(0), "1. Front");
        assert_eq!(csv.column_label(1), "Column 2");
        assert_eq!(csv.column_label(2), "Column 3");
    }

    #[test]
    fn the_mapping_prefers_names_then_positions() {
        let header = fields(&["Question", "Back"]);
        let model = fields(&["Front", "Back"]);
        assert_eq!(initial_mapping(&header, &model), vec![Some(0), Some(1)]);

        let header = fields(&["Front", "Answer"]);
        assert_eq!(initial_mapping(&header, &model), vec![Some(0), Some(1)]);

        let short = fields(&["Front"]);
        assert_eq!(initial_mapping(&short, &model), vec![Some(0), None]);
    }

    #[test]
    fn a_file_too_narrow_for_the_note_type_names_the_missing_fields() {
        let model = fields(&["Front", "Back", "Extra"]);
        let error = validate_mapping(&model, &[Some(0), Some(1), None], 2)
            .err()
            .map(|failure| failure.to_string())
            .unwrap_or_default();
        assert!(error.contains("cannot fill Extra"), "{error}");
        assert!(
            validate_mapping(&model, &[Some(0), Some(1), Some(2)], 3).is_ok()
        );
    }

    #[test]
    fn two_fields_cannot_share_a_column() {
        let model = fields(&["Front", "Back"]);
        let error = validate_mapping(&model, &[Some(0), Some(0)], 2)
            .err()
            .map(|failure| failure.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("Front and Back both use column 1"),
            "{error}"
        );
    }

    #[test]
    fn rows_fill_fields_by_column_and_pad_missing_ones() {
        let row = fields(&["one"]);
        assert_eq!(row_fields(&row, &[Some(0), Some(1)]), fields(&["one", ""]));
    }

    // CSV reading and column mapping, generalized from the quoted-field and
    // short-row example cases above.

    fn field_strategy() -> impl Strategy<Value = String> {
        vec(
            select(vec!['a', 'b', ',', ';', '"', '\n', ' ', '\t']),
            0..12,
        )
        .prop_map(|chars| chars.iter().collect())
    }

    fn quoted_cell(field: &str) -> String {
        if field.contains([',', ';', '\t', '\n', '"']) {
            format!("\"{}\"", field.replace('"', "\"\""))
        } else {
            field.to_owned()
        }
    }

    /// Blank records (every field empty or whitespace) are skipped by the
    /// reader, so give each generated record one real field.
    fn ensure_real_field(record: &mut [String]) {
        if record.iter().all(|field| field.trim().is_empty())
            && let Some(first) = record.first_mut()
        {
            *first = String::from("x");
        }
    }

    fn table_text(header: &[String], rows: &[Vec<String>]) -> String {
        let mut text = String::new();
        for record in once(header).chain(rows.iter().map(Vec::as_slice)) {
            let line: Vec<String> =
                record.iter().map(|field| quoted_cell(field)).collect();
            text.push_str(&line.join(","));
            text.push('\n');
        }
        text
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn generated_tables_parse_back_to_the_same_records(
            header in vec(field_strategy(), 2..5),
            rows in vec(
                vec(field_strategy(), 2..5),
                0..4,
            ),
        ) {
            let mut header = header;
            let mut rows = rows;
            // Blank records (every field empty or whitespace) are skipped by
            // the reader, so give each generated record one real field.
            for record in once(&mut header).chain(rows.iter_mut()) {
                ensure_real_field(record);
            }
            let text = table_text(&header, &rows);
            let parsed = parse(text.as_bytes()).unwrap();
            prop_assert_eq!(parsed.delimiter, ',');
            prop_assert_eq!(&parsed.header, &header);
            prop_assert_eq!(&parsed.rows, &rows);
        }

        #[test]
        fn a_quoted_field_left_open_is_rejected(
            field in string_regex("[a-z\\n,; ]{0,20}").unwrap()
        ) {
            let text = format!("one,two\n\"{field}");
            prop_assert!(parse(text.as_bytes()).is_err(), "{text:?}");
        }

        #[test]
        fn mappings_follow_their_oracles(
            header in vec(
                string_regex("[A-Za-z ]{0,8}").unwrap(),
                0..5,
            ),
            note_fields in vec(
                string_regex("[A-Za-z ]{0,8}").unwrap(),
                0..5,
            ),
            picks in vec(
                (0u32..4, 0usize..5),
                0..5,
            ),
        ) {
            let want_initial: Vec<Option<usize>> = note_fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    let named = header.iter().position(|name| {
                        name.trim().eq_ignore_ascii_case(field.trim())
                    });
                    named.or_else(|| header.get(index).map(|_| index))
                })
                .collect();
            prop_assert_eq!(initial_mapping(&header, &note_fields), want_initial);

            let columns = header.len();
            let mapping: Vec<Option<usize>> = picks
                .iter()
                .map(|(kind, pick)| match kind {
                    0 => None,
                    1 => Some(pick.rem_euclid(columns.max(1))),
                    _ => Some(*pick),
                })
                .collect();
            let missing = note_fields.iter().enumerate().any(|(index, _)| {
                mapping.get(index).copied().flatten().is_none_or(|c| c >= columns)
            });
            let mut seen = Vec::new();
            let mut duplicate = false;
            for column in mapping.iter().take(note_fields.len()).flatten() {
                let column = *column;
                if column < columns && seen.contains(&column) {
                    duplicate = true;
                }
                seen.push(column);
            }
            prop_assert_eq!(
                validate_mapping(&note_fields, &mapping, columns).is_ok(),
                !missing && !duplicate,
                "mapping {:?}, columns {}, fields {:?}", mapping, columns, note_fields
            );

            let row: Vec<String> = header.iter().enumerate().map(|(i, _)| format!("c{i}")).collect();
            let want_row: Vec<String> = mapping
                .iter()
                .map(|column| {
                    column
                        .and_then(|c| row.get(c))
                        .cloned()
                        .unwrap_or_default()
                })
                .collect();
            prop_assert_eq!(row_fields(&row, &mapping), want_row);
        }
    }
}
