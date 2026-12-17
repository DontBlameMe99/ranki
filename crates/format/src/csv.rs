use std::iter::Peekable;
use std::mem;
use std::str;
use std::str::Chars;

use crate::FormatError;

const DELIMITERS: [char; 3] = [',', ';', '\t'];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Csv {
    pub delimiter: char,
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub directives: Directives,
    pub has_header: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HtmlMode {
    #[default]
    Plain,
    Html,
    Escape,
}

impl HtmlMode {
    fn from_directive(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "true" => Self::Html,
            "false" => Self::Escape,
            _ => Self::Plain,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TagsColumn {
    #[default]
    None,
    Header(usize),
    Directive(usize),
}

impl TagsColumn {
    #[must_use]
    pub const fn index(self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Header(index) | Self::Directive(index) => Some(index),
        }
    }

    #[must_use]
    pub const fn inferred_from_header(self) -> bool {
        matches!(self, Self::Header(_))
    }

    #[must_use]
    pub const fn clear_header_inference(self) -> Self {
        match self {
            Self::Header(_) => Self::None,
            other @ (Self::None | Self::Directive(_)) => other,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Directives {
    /// `#html` directive: plain, HTML field text, or escape plain text on the way in.
    pub html: HtmlMode,
    pub tags: Vec<String>,
    pub deck: Option<String>,
    pub notetype: Option<String>,
    pub deck_column: Option<usize>,
    pub notetype_column: Option<usize>,
    pub tags_column: TagsColumn,
    pub named_columns: bool,
}

impl Csv {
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

pub fn parse(bytes: &[u8]) -> Result<Csv, FormatError> {
    let decoded = str::from_utf8(bytes)
        .map_err(|_| FormatError::new("the file is not UTF-8 text"))?;
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(decoded);
    let mut parsed = Annotations::new(text);
    parsed.read_directives();
    let Annotations {
        body,
        mut directives,
        delimiter: named_delimiter,
        columns,
    } = parsed;
    let delimiter = named_delimiter.unwrap_or_else(|| detect_delimiter(body));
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
    if directives.tags_column.index().is_none() {
        directives.tags_column = header
            .iter()
            .position(|name| name.trim().eq_ignore_ascii_case("tags"))
            .map_or(TagsColumn::None, TagsColumn::Header);
    }
    if directives.html == HtmlMode::Escape {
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

pub fn escape_plain_text(field: &mut String) {
    if field.contains(['<', '>', '&']) {
        *field = field
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
    }
}

struct Annotations<'a> {
    body: &'a str,
    directives: Directives,
    delimiter: Option<char>,
    columns: Option<String>,
}

impl<'a> Annotations<'a> {
    const fn new(body: &'a str) -> Self {
        Self {
            body,
            directives: Directives {
                html: HtmlMode::Plain,
                tags: Vec::new(),
                deck: None,
                notetype: None,
                deck_column: None,
                notetype_column: None,
                tags_column: TagsColumn::None,
                named_columns: false,
            },
            delimiter: None,
            columns: None,
        }
    }

    fn read_directives(&mut self) {
        while let Some(line) = self.body.strip_prefix('#') {
            let (directive, rest) = line.split_once('\n').unwrap_or((line, ""));
            self.body = rest;
            let trimmed = directive.trim_end().trim_end_matches('\r');
            self.apply_directive(trimmed);
        }
    }

    fn apply_directive(&mut self, text: &str) {
        let Some((raw_key, raw_value)) = text.split_once(':') else {
            return;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let value = raw_value.trim();
        match key.as_str() {
            "separator" => self.delimiter = separator_named(value),
            "html" => {
                self.directives.html = HtmlMode::from_directive(value);
            }
            "tags" => {
                self.directives.tags =
                    value.split_whitespace().map(str::to_owned).collect();
            }
            "tags column" => {
                self.directives.tags_column = column_directive(value)
                    .map_or(TagsColumn::None, TagsColumn::Directive);
            }
            "deck" => self.directives.deck = nonempty_value(value),
            "deck column" => {
                self.directives.deck_column = column_directive(value);
            }
            "notetype" => self.directives.notetype = nonempty_value(value),
            "notetype column" => {
                self.directives.notetype_column = column_directive(value);
            }
            "columns" => {
                self.columns = Some(value.to_owned());
            }
            _ => {}
        }
    }
}

fn nonempty_value(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn column_directive(value: &str) -> Option<usize> {
    value
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|one_based| one_based.checked_sub(1))
}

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
    if let Some(column) = csv.directives.tags_column.index()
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
    use super::HtmlMode;
    use super::TagsColumn;
    use super::parse;
    use super::row_tags;

    #[test]
    fn directives_name_the_file_and_its_columns() {
        let csv = parse(
            b"#separator:tab\n#html:false\n#tags:spanish verbs\n#deck column:3\n#notetype:Basic\nFront\tBack\tDeck\nuno\tone\tSpanish\n",
        )
        .unwrap();
        assert_eq!(csv.delimiter, '\t');
        assert_eq!(csv.directives.html, HtmlMode::Escape);
        assert_eq!(csv.directives.tags, ["spanish", "verbs"]);
        assert_eq!(csv.directives.notetype.as_deref(), Some("Basic"));
        assert_eq!(csv.directives.deck_column, Some(2));
        assert!(csv.has_header);
        assert_eq!(csv.rows, [["uno", "one", "Spanish"]]);
        assert_eq!(row_tags(&csv, &csv.rows[0]), ["spanish", "verbs"]);
        let csv =
            parse(b"#html:false\nFront,Back\n<b>x</b> & y,plain\n").unwrap();
        assert_eq!(csv.rows[0][0], "&lt;b&gt;x&lt;/b&gt; &amp; y");
        assert_eq!(csv.rows[0][1], "plain");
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
        let csv = parse(b"Front,Back,Tags\nuno,one,spanish verbs\n").unwrap();
        assert_eq!(csv.directives.tags_column, TagsColumn::Header(2));
        assert_eq!(row_tags(&csv, &csv.rows[0]), ["spanish", "verbs"]);
    }
}
