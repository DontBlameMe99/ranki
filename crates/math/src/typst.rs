use std::mem::take;
use std::ops::Range;

use tylax::T2LOptions;
use typst_syntax::ast::AstNode;
use typst_syntax::{SyntaxKind, SyntaxNode, ast};

use crate::cloze_signature;
use crate::commands::NAMED_COMMANDS;
use crate::gate::{check_mathjax, mask_text_bodies};
use crate::is_name_char;
use crate::matrix::parenthesized;
use crate::scan::balanced_group_end;
use crate::scan::control_word;
use crate::tylax_idents;

struct Equation {
    range: Range<usize>,
    display: bool,
}

pub fn to_storage(field: &str) -> Result<String, String> {
    let tags = tag_ranges(field);
    let equations = equations(field, &tags)?;
    reject_stray_dollars(field, &equations, &tags)?;
    let mut output = String::with_capacity(field.len());
    let mut cursor = 0usize;
    for equation in &equations {
        output.push_str(field.get(cursor..equation.range.start).unwrap_or(""));
        output.push_str(&convert_equation(field, equation)?);
        cursor = equation.range.end;
    }
    output.push_str(field.get(cursor..).unwrap_or(""));
    if cloze_signature(field) != cloze_signature(&output) {
        return Err(String::from(
            "math would change the cloze markers in this field",
        ));
    }
    Ok(output)
}

fn convert_equation(
    field: &str,
    equation: &Equation,
) -> Result<String, String> {
    let source = field.get(equation.range.clone()).unwrap_or("");
    let options = T2LOptions {
        math_only: true,
        block_math_mode: equation.display,
        ..T2LOptions::default()
    };
    let (text, repairs) = typst_repairs(source)?;
    let result = tylax::typst_to_latex_with_diagnostics(&text, &options);
    if let Some(warning) = result.warnings.first() {
        return Err(format!("unsupported Typst math: {}", warning.message));
    }
    let converted = unwrap_math(result.output.trim());
    let flat = flatten(converted);
    if flat.is_empty() {
        return Err(String::from("math is empty after conversion"));
    }
    let normalized = parenthesized(&repaired(&flat));
    let augmented = augment_arrays(&normalized, &repairs)?;
    let latex = align_rows(&augmented);
    check_mathjax(&latex)?;
    let (open, close) = if equation.display {
        ("\\[", "\\]")
    } else {
        ("\\(", "\\)")
    };
    Ok(format!("{open}{latex}{close}"))
}

struct Repairs {
    marker: String,
    augments: Vec<usize>,
}

fn marker_prefix(source: &str) -> String {
    let mut prefix = String::from(AUGMENT_MARKER);
    while source.contains(&prefix) {
        prefix.push('Z');
    }
    prefix
}

fn typst_repairs(source: &str) -> Result<(String, Repairs), String> {
    let mut repairs = Repairs {
        marker: marker_prefix(source),
        augments: Vec::new(),
    };
    let text = call_repairs(&set_notation(source), &mut repairs)?;
    Ok((delimiter_names(&text), repairs))
}

fn set_notation(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    let mut quoted = false;
    while let Some(character) = rest.chars().next() {
        if character == '"' {
            quoted = !quoted;
        } else if !quoted && let Some(after) = braces_after_set(rest) {
            output.push('{');
            rest = after;
            continue;
        }
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or("");
    }
    output
}

fn braces_after_set(source: &str) -> Option<&str> {
    ["set", "Set"].into_iter().find_map(|name| {
        source
            .strip_prefix('\\')?
            .strip_prefix(name)?
            .strip_prefix('{')?;
        source.get(name.len().saturating_add(2)..)
    })
}

fn call_repairs(source: &str, repairs: &mut Repairs) -> Result<String, String> {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some((name, at)) = next_call(rest) {
        output.push_str(rest.get(..at).unwrap_or_default());
        let open = rest
            .get(at.saturating_add(name.len())..)
            .unwrap_or_default();
        let Some(end) = closing_paren(open) else {
            output.push_str(rest.get(at..).unwrap_or_default());
            return Ok(output);
        };
        let inner =
            call_repairs(open.get(1..end).unwrap_or_default(), repairs)?;
        output.push_str(&call_text(name, &inner, repairs)?);
        rest = open.get(end.saturating_add(1)..).unwrap_or_default();
    }
    output.push_str(rest);
    Ok(output)
}

fn next_call(source: &str) -> Option<(&'static str, usize)> {
    let mut at = 0usize;
    let mut rest = source;
    while let Some(character) = rest.chars().next() {
        if character == '"' {
            let length = string_length(rest);
            at = at.saturating_add(length);
            rest = rest.get(length..).unwrap_or_default();
            continue;
        }
        let found =
            CALLS.into_iter().find(|name| starts_call(source, at, name));
        if let Some(name) = found {
            return Some((name, at));
        }
        at = at.saturating_add(character.len_utf8());
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
    }
    None
}

fn starts_call(source: &str, at: usize, name: &str) -> bool {
    let head = source
        .get(..at)
        .and_then(|before| before.chars().next_back());
    let called = source
        .get(at..)
        .and_then(|from| from.strip_prefix(name))
        .is_some_and(|arguments| arguments.starts_with('('));
    !head.is_some_and(is_name_char) && called
}

fn string_length(source: &str) -> usize {
    let mut length = 0usize;
    let mut escaped = false;
    for character in source.chars() {
        length = length.saturating_add(character.len_utf8());
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' if length > 1 => return length,
            _ => {}
        }
    }
    length
}

const DEFAULT_DELIMITER: &str = "\"(\"";

const AUGMENT_MARKER: &str = "RANKIAUGMENT";

const CALLS: [&str; 6] = ["mat", "vec", "serif", "scr", "class", "primes"];

fn call_text(
    name: &str,
    inner: &str,
    repairs: &mut Repairs,
) -> Result<String, String> {
    let keep = || format!("{name}({inner})");
    let parts = arguments(inner);
    let value = |index: usize| parts.get(index).map(|part| part.trim());
    match name {
        // Typst reads a primes count written with a leading # as code.
        "primes" => Ok(value(0)
            .map(|count| count.strip_prefix('#').unwrap_or(count))
            .and_then(|count| {
                count.parse::<usize>().ok().filter(|parsed| *parsed <= 100)
            })
            .map_or_else(keep, |count| "'".repeat(count))),
        "class" => Ok(value(1).map_or_else(keep, str::to_owned)),
        "serif" => Ok(format!("italic({inner})")),
        "scr" => Ok(format!("cal({inner})")),
        "vec" => vector_text(&parts),
        _ => matrix_text(inner, &parts, repairs),
    }
}

fn matrix_text(
    inner: &str,
    parts: &[String],
    repairs: &mut Repairs,
) -> Result<String, String> {
    let Some(value) = named_value(parts, "augment") else {
        return Ok(matrix_call(inner, parts));
    };
    let stripped = remove_named(inner, "augment");
    let Some(columns) = augment_columns(value)? else {
        return Ok(matrix_call(&stripped, parts));
    };
    let index = repairs.augments.len();
    repairs.augments.push(columns);
    let marker_cell = format!("\"{}{index}\"", repairs.marker);
    let with_marker = if stripped.trim().is_empty() {
        marker_cell
    } else {
        format!("{stripped}; {marker_cell}")
    };
    Ok(matrix_call(&with_marker, parts))
}

fn matrix_call(inner: &str, parts: &[String]) -> String {
    match delim(parts) {
        Some(_) => format!("mat({inner})"),
        None => format!("mat(delim: {DEFAULT_DELIMITER}, {inner})"),
    }
}

fn augment_arrays(latex: &str, repairs: &Repairs) -> Result<String, String> {
    if repairs.augments.is_empty() {
        return Ok(latex.to_owned());
    }
    let output = rewrite_environments(latex, repairs)?;
    if find_marker(&output, 0, &repairs.marker).is_some() {
        return Err(String::from(
            "matrix augmentation did not attach to a matrix",
        ));
    }
    Ok(output)
}

fn rewrite_environments(
    latex: &str,
    repairs: &Repairs,
) -> Result<String, String> {
    let mut output = String::with_capacity(latex.len());
    let mut cursor = 0usize;
    while let Some(rest) = latex.get(cursor..) {
        let Some(offset) = rest.find('\\') else {
            output.push_str(rest);
            break;
        };
        let at = cursor.saturating_add(offset);
        output.push_str(latex.get(cursor..at).unwrap_or_default());
        if let Some(end) = text_group_end(latex, at) {
            output.push_str(latex.get(at..end).unwrap_or_default());
            cursor = end;
            continue;
        }
        let Some((name, body_start, body_end, end)) =
            environment_bounds(latex, at)
        else {
            let length = rest.chars().next().map_or(1, char::len_utf8);
            let step = at.saturating_add(length);
            output.push_str(latex.get(at..step).unwrap_or_default());
            cursor = step;
            continue;
        };
        let raw_body = latex.get(body_start..body_end).unwrap_or_default();
        let body = rewrite_environments(raw_body, repairs)?;
        if let Some(replacement) = array_from_marker(&name, &body, repairs)? {
            output.push_str(&replacement);
        } else {
            output.push_str(latex.get(at..body_start).unwrap_or_default());
            output.push_str(&body);
            output.push_str(latex.get(body_end..end).unwrap_or_default());
        }
        cursor = end;
    }
    Ok(output)
}

fn array_from_marker(
    name: &str,
    body: &str,
    repairs: &Repairs,
) -> Result<Option<String>, String> {
    let Some((marker_at, index, marker_end)) =
        find_marker(body, 0, &repairs.marker)
    else {
        return Ok(None);
    };
    let Some(columns) = repairs.augments.get(index) else {
        return Err(String::from("unresolved matrix augmentation marker"));
    };
    let cleaned = strip_marker_row(body, marker_at, marker_end);
    let counted = matrix_columns(&cleaned);
    let spec = column_spec(counted, *columns)?;
    Ok(Some(array_environment(name, &spec, &cleaned)))
}

fn strip_marker_row(body: &str, marker_at: usize, marker_end: usize) -> String {
    let head = body.get(..marker_at).unwrap_or_default().trim_end();
    let without_separator = head.strip_suffix("\\\\").unwrap_or(head);
    let tail = body.get(marker_end..).unwrap_or_default().trim_start();
    let mut cleaned = String::with_capacity(body.len());
    cleaned.push_str(without_separator);
    cleaned.push_str(tail);
    let mut trimmed = cleaned.trim_end().to_owned();
    trimmed.push(' ');
    trimmed
}

fn find_marker(
    latex: &str,
    from: usize,
    marker: &str,
) -> Option<(usize, usize, usize)> {
    let needle = format!("\\text{{{marker}");
    let mut cursor = from;
    while let Some(rest) = latex.get(cursor..) {
        let offset = rest.find(&needle)?;
        let at = cursor.saturating_add(offset);
        let digits_start = at.saturating_add(needle.len());
        let after = latex.get(digits_start..)?;
        let close = after.find('}')?;
        let digits = after.get(..close)?;
        let parsed = digits.parse::<usize>().ok().filter(|_| {
            !digits.is_empty()
                && digits.chars().all(|digit| digit.is_ascii_digit())
        });
        if let Some(index) = parsed {
            let end = digits_start.saturating_add(close).saturating_add(1);
            return Some((at, index, end));
        }
        cursor = at.saturating_add(1);
    }
    None
}

fn text_group_end(latex: &str, at: usize) -> Option<usize> {
    let after = latex.get(at..)?;
    if !after.starts_with("\\text{") {
        return None;
    }
    let group = after.get("\\text".len()..)?;
    let end = balanced_group_end(group, 1, false)?;
    Some(at.saturating_add("\\text".len()).saturating_add(end))
}

fn environment_command(latex: &str, at: usize) -> Option<(bool, usize)> {
    let after = latex.get(at..)?;
    let (open, head) = match after.strip_prefix("\\begin{") {
        Some(tail) => (true, tail),
        None => (false, after.strip_prefix("\\end{")?),
    };
    let close = head.find('}')?;
    let width = if open {
        "\\begin{".len()
    } else {
        "\\end{".len()
    };
    let end = at
        .saturating_add(width)
        .saturating_add(close)
        .saturating_add(1);
    Some((open, end))
}

fn environment_bounds(
    latex: &str,
    begin: usize,
) -> Option<(String, usize, usize, usize)> {
    let after = latex.get(begin..)?.strip_prefix("\\begin{")?;
    let close = after.find('}')?;
    let name = after.get(..close)?.to_owned();
    let body_start = begin
        .saturating_add("\\begin{".len())
        .saturating_add(close)
        .saturating_add(1);
    let mut depth = 1usize;
    let mut cursor = body_start;
    while let Some(rest) = latex.get(cursor..) {
        let Some(offset) = rest.find('\\') else {
            break;
        };
        let at = cursor.saturating_add(offset);
        if let Some(end) = text_group_end(latex, at) {
            cursor = end;
            continue;
        }
        let Some((open, end)) = environment_command(latex, at) else {
            cursor = at.saturating_add(1);
            continue;
        };
        depth = depth
            .saturating_add(usize::from(open))
            .saturating_sub(usize::from(!open));
        if !open && depth == 0 {
            return Some((name, body_start, at, end));
        }
        cursor = end;
    }
    None
}

struct Grid {
    most: usize,
    columns: usize,
    braces: usize,
    environments: usize,
}

impl Grid {
    fn row_break(&mut self) {
        if self.braces == 0 && self.environments == 0 {
            self.most = self.most.max(self.columns);
            self.columns = 1;
        }
    }

    const fn character(&mut self, character: char) {
        match character {
            '{' => self.braces = self.braces.saturating_add(1),
            '}' => self.braces = self.braces.saturating_sub(1),
            '&' if self.braces == 0 && self.environments == 0 => {
                self.columns = self.columns.saturating_add(1);
            }
            _ => {}
        }
    }
}

fn matrix_columns(body: &str) -> usize {
    let mut columns = Grid {
        most: 1,
        columns: 1,
        braces: 0,
        environments: 0,
    };
    let mut cursor = 0usize;
    while let Some(rest) = body.get(cursor..) {
        let Some(character) = rest.chars().next() else {
            break;
        };
        if character == '\\' {
            cursor = column_command(body, cursor, &mut columns);
            continue;
        }
        columns.character(character);
        cursor = cursor.saturating_add(character.len_utf8());
    }
    columns.most.max(columns.columns)
}

fn column_command(body: &str, cursor: usize, columns: &mut Grid) -> usize {
    let rest = body.get(cursor..).unwrap_or_default();
    if rest.starts_with("\\\\") {
        columns.row_break();
        return cursor.saturating_add(2);
    }
    if let Some((open, end)) = environment_command(body, cursor) {
        columns.environments = columns
            .environments
            .saturating_add(usize::from(open))
            .saturating_sub(usize::from(!open));
        return end;
    }
    if let Some(end) = text_group_end(body, cursor) {
        return end;
    }
    let (_, end) = control_word(rest, 0);
    cursor.saturating_add(end.max(1))
}

fn column_spec(columns: usize, augment: usize) -> Result<String, String> {
    if augment > columns {
        return Err(String::from(
            "mat augment cannot exceed the number of columns",
        ));
    }
    let mut spec = String::with_capacity(columns.saturating_add(1));
    for column in 1..=columns {
        spec.push('c');
        if column == augment {
            spec.push('|');
        }
    }
    Ok(spec)
}

fn array_environment(name: &str, spec: &str, body: &str) -> String {
    let array = format!("\\begin{{array}}{{{spec}}}{body}\\end{{array}}");
    match name {
        "pmatrix" => format!("\\begin{{pmatrix}}{array}\\end{{pmatrix}}"),
        "bmatrix" => format!("\\begin{{bmatrix}}{array}\\end{{bmatrix}}"),
        "Bmatrix" => format!("\\begin{{Bmatrix}}{array}\\end{{Bmatrix}}"),
        "vmatrix" => format!("\\begin{{vmatrix}}{array}\\end{{vmatrix}}"),
        "Vmatrix" => format!("\\begin{{Vmatrix}}{array}\\end{{Vmatrix}}"),
        _ => format!("\\begin{{matrix}}{array}\\end{{matrix}}"),
    }
}

fn named(part: &str) -> Option<(&str, &str)> {
    let trimmed = part.trim();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (index, character) in trimmed.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '(' | '[' | '{' if !quoted => depth = depth.saturating_add(1),
            ')' | ']' | '}' if !quoted => depth = depth.saturating_sub(1),
            ':' if !quoted && depth == 0 => {
                let key = trimmed.get(..index).unwrap_or_default().trim();
                let value = trimmed
                    .get(index.saturating_add(1)..)
                    .unwrap_or_default()
                    .trim();
                return Some((key, value));
            }
            _ => {}
        }
    }
    None
}

fn named_value<'a>(parts: &'a [String], name: &str) -> Option<&'a str> {
    parts.iter().find_map(|part| {
        let (key, value) = named(part)?;
        (key == name).then_some(value)
    })
}

fn augment_columns(value: &str) -> Result<Option<usize>, String> {
    let bare = value.strip_prefix('#').unwrap_or(value).trim();
    if bare == "none" {
        return Ok(None);
    }
    bare.parse::<usize>()
        .ok()
        .filter(|columns| *columns > 0)
        .map(Some)
        .ok_or_else(|| {
            String::from("mat augment must be a positive column number")
        })
}

struct Segment {
    start: usize,
    end: usize,
    separator: Option<usize>,
}

fn remove_named(inner: &str, name: &str) -> String {
    let segments = segments(inner);
    let Some(target) = segments.iter().position(|segment| {
        let text = inner.get(segment.start..segment.end).unwrap_or_default();
        named_segment(text, name)
    }) else {
        return inner.to_owned();
    };
    let Some(segment) = segments.get(target) else {
        return inner.to_owned();
    };
    let previous = target.checked_sub(1).and_then(|index| segments.get(index));
    let previous_separator = previous.and_then(|segment| segment.separator);
    let trailing = segment.separator;
    let trailing_semicolon = trailing.is_some_and(|separator| {
        inner
            .get(separator..)
            .is_some_and(|rest| rest.starts_with(';'))
    });
    let (start, end) = match trailing {
        Some(_) if trailing_semicolon && previous_separator.is_some() => {
            (previous_separator.unwrap_or(segment.start), segment.end)
        }
        Some(separator) => (segment.start, separator.saturating_add(1)),
        None => (previous_separator.unwrap_or(0), inner.len()),
    };
    let mut output = String::with_capacity(inner.len());
    output.push_str(inner.get(..start).unwrap_or_default());
    output.push_str(inner.get(end..).unwrap_or_default());
    output
}

fn named_segment(text: &str, name: &str) -> bool {
    named(text).is_some_and(|(key, _)| key == name)
}

fn segments(inner: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (index, character) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '(' | '[' | '{' if !quoted => depth = depth.saturating_add(1),
            ')' | ']' | '}' if !quoted => depth = depth.saturating_sub(1),
            ',' | ';' if !quoted && depth == 0 => {
                segments.push(Segment {
                    start,
                    end: index,
                    separator: Some(index),
                });
                start = index.saturating_add(character.len_utf8());
            }
            _ => {}
        }
    }
    segments.push(Segment {
        start,
        end: inner.len(),
        separator: None,
    });
    segments
}

fn vector_text(parts: &[String]) -> Result<String, String> {
    if named_value(parts, "augment").is_some() {
        return Err(String::from("vec does not support augment"));
    }
    let rows: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|part| !part.is_empty() && named(part).is_none())
        .collect();
    if rows.is_empty() {
        return Ok(format!("mat(delim: {DEFAULT_DELIMITER})"));
    }
    let chosen = delim(parts).unwrap_or(DEFAULT_DELIMITER);
    Ok(format!("mat(delim: {chosen}, {})", rows.join("; ")))
}

fn delim(parts: &[String]) -> Option<&str> {
    named_value(parts, "delim").filter(|value| !value.is_empty())
}

fn arguments(inner: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for character in inner.chars() {
        if escaped {
            escaped = false;
            current.push(character);
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '(' | '[' | '{' if !quoted => depth = depth.saturating_add(1),
            ')' | ']' | '}' if !quoted => depth = depth.saturating_sub(1),
            ',' | ';' if !quoted && depth == 0 => {
                arguments.push(take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    arguments.push(current);
    arguments
}

fn closing_paren(source: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (index, character) in source.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => depth = depth.saturating_add(1),
            ')' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && !quoted && character == ')' {
            return Some(index);
        }
    }
    None
}

fn delimiter_names(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(character) = rest.chars().next() {
        if character == '"' {
            let length = string_length(rest);
            output.push_str(rest.get(..length).unwrap_or_default());
            rest = rest.get(length..).unwrap_or_default();
            continue;
        }
        if character.is_ascii_alphabetic() {
            let length = copy_name(rest, &mut output);
            rest = rest.get(length..).unwrap_or_default();
            continue;
        }
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
    }
    output
}

fn copy_name(source: &str, output: &mut String) -> usize {
    let length: usize = source
        .chars()
        .take_while(|letter| is_name_char(*letter))
        .map(char::len_utf8)
        .sum();
    let word = source.get(..length).unwrap_or_default();
    match DELIMITER_NAMES.iter().find(|(name, _)| *name == word) {
        Some((_, replacement)) => push_delimiter(output, replacement),
        None => output.push_str(word),
    }
    length
}

const DELIMITER_NAMES: [(&str, &str); 4] = [
    ("paren.l", "("),
    ("paren.r", ")"),
    ("bracket.l", "["),
    ("bracket.r", "]"),
];

fn push_delimiter(output: &mut String, replacement: &str) {
    if output.trim_end().ends_with("delim:") {
        output.push('"');
        output.push_str(replacement);
        output.push('"');
        return;
    }
    output.push_str(replacement);
}

fn repaired(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(character) = rest.chars().next() {
        if character == '\\' {
            rest = keep_command(rest, &mut output);
            continue;
        }
        if character.is_ascii_alphabetic() {
            let length = identifier_length(rest);
            let word = rest.get(..length).unwrap_or(rest);
            match tylax_idents::replacement(word) {
                Some(latex) => output.push_str(latex),
                None => output.push_str(word),
            }
            rest = rest.get(length..).unwrap_or("");
            continue;
        }
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or("");
    }
    output
}

fn identifier_length(latex: &str) -> usize {
    latex
        .chars()
        .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '.')
        .count()
}

fn keep_command<'a>(latex: &'a str, output: &mut String) -> &'a str {
    if latex.get(1..).is_none() {
        output.push('\\');
        return "";
    }
    let (name, word_end) = control_word(latex, 0);
    let alphabetic =
        name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    let command_end = if alphabetic { word_end } else { 1 };
    let command = latex.get(..command_end).unwrap_or(latex);
    output.push_str(command);
    let rest = latex.get(command.len()..).unwrap_or("");
    if alphabetic && NAMED_COMMANDS.contains(&command.get(1..).unwrap_or("")) {
        let (argument, tail) = match balanced_group_end(rest, 1, false) {
            Some(end) if rest.starts_with('{') => (
                rest.get(..end).unwrap_or(rest),
                rest.get(end..).unwrap_or(""),
            ),
            _ if rest.starts_with('{') => (rest, ""),
            _ => ("", rest),
        };
        output.push_str(argument);
        return tail;
    }
    rest
}

fn flatten(latex: &str) -> String {
    let normalized = latex.replace("\r\n", "\n");
    let paired = normalized.replace("\\\\\n", "\\\\ ");
    let broken = paired.replace("\\\n", "\\\\ ");
    escape_text(&escape_percent(
        &broken.split_whitespace().collect::<Vec<_>>().join(" "),
    ))
}

fn escape_text(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(start) = rest.find("\\text{") {
        let (before, from) = rest.split_at(start);
        output.push_str(before);
        output.push_str("\\text{");
        let Some(after) = from.get("\\text{".len()..) else {
            return output;
        };
        let Some(end) = after.find('}') else {
            output.push_str(after);
            return output;
        };
        let content = after.get(..end).unwrap_or_default();
        output.push_str(&escaped_text(content));
        output.push('}');
        rest = after.get(end.saturating_add(1)..).unwrap_or("");
    }
    output.push_str(rest);
    output
}

fn escape_percent(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut escaped = false;
    for character in latex.chars() {
        if character == '%' && !escaped {
            output.push('\\');
        }
        output.push(character);
        escaped = character == '\\' && !escaped;
    }
    output
}

fn escaped_text(content: &str) -> String {
    let mut output = String::with_capacity(content.len());
    let mut chars = content.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            output.push(character);
            output.extend(chars.next());
            continue;
        }
        if matches!(character, '&' | '#' | '_') {
            output.push('\\');
        }
        output.push(character);
    }
    output
}

fn align_rows(latex: &str) -> String {
    if !needs_environment(latex) {
        return latex.to_owned();
    }
    let mut wrapped = String::with_capacity(
        latex
            .len()
            .saturating_add("\\begin{aligned}\\end{aligned}".len()),
    );
    wrapped.push_str("\\begin{aligned} ");
    wrapped.push_str(latex);
    wrapped.push_str(" \\end{aligned}");
    wrapped
}

fn needs_environment(latex: &str) -> bool {
    let masked = mask_text_bodies(latex);
    let mut depth = 0usize;
    let mut rest = masked.as_str();
    while let Some(offset) = rest.find(['&', '\\']) {
        let window = rest.get(offset..).unwrap_or_default();
        let starts_environment = window
            .strip_prefix('\\')
            .is_some_and(|after| after.starts_with("begin{"));
        let ends_environment = window
            .strip_prefix('\\')
            .is_some_and(|after| after.starts_with("end{"));
        if (window.starts_with('&') || window.starts_with("\\\\")) && depth == 0
        {
            return true;
        }
        if ends_environment {
            depth = depth.saturating_sub(1);
        } else if starts_environment {
            depth = depth.saturating_add(1);
        }
        rest = rest.get(offset.saturating_add(1)..).unwrap_or_default();
    }
    false
}

fn unwrap_math(output: &str) -> &str {
    let opened = output.strip_prefix('$').unwrap_or(output).trim();
    let closed = opened.strip_suffix('$').unwrap_or(opened).trim();
    let bracketed = closed.strip_prefix("\\[").unwrap_or(closed);
    bracketed.strip_suffix("\\]").unwrap_or(bracketed).trim()
}

fn equations(
    field: &str,
    tags: &[Range<usize>],
) -> Result<Vec<Equation>, String> {
    let root = typst_syntax::parse(field);
    let mut scan = Scan {
        tags,
        found: Vec::new(),
    };
    let mut cursor = 0usize;
    collect(&root, &mut cursor, &mut scan)?;
    Ok(scan.found)
}

struct Scan<'a> {
    tags: &'a [Range<usize>],
    found: Vec<Equation>,
}

fn collect(
    node: &SyntaxNode,
    cursor: &mut usize,
    scan: &mut Scan<'_>,
) -> Result<(), String> {
    let start = *cursor;
    if node.kind() == SyntaxKind::Equation {
        let length = node.len();
        *cursor = (*cursor).saturating_add(length);
        if !inside(scan.tags, start) {
            scan.found.push(read_equation(node, start..*cursor)?);
        }
        return Ok(());
    }
    if node.children().len() == 0 {
        *cursor = (*cursor).saturating_add(node.len());
        return Ok(());
    }
    for child in node.children() {
        collect(child, cursor, scan)?;
    }
    Ok(())
}

fn read_equation(
    node: &SyntaxNode,
    range: Range<usize>,
) -> Result<Equation, String> {
    let mut children = node.children();
    let opens =
        children.next().map(SyntaxNode::kind) == Some(SyntaxKind::Dollar);
    let closes =
        children.next_back().map(SyntaxNode::kind) == Some(SyntaxKind::Dollar);
    if !opens || !closes {
        return Err(String::from(
            "unclosed math: add a closing $, or escape a literal dollar as \\$",
        ));
    }
    let Some(equation) = node.cast::<ast::Equation>() else {
        return Err(String::from("unreadable math span"));
    };
    let body = equation.body().to_untyped();
    if body.full_text().trim().is_empty() {
        return Err(String::from(
            "empty math: put an expression between the $ signs, or delete the math block",
        ));
    }
    reject_typst_code(body)?;
    reject_cloze_braces(body)?;
    Ok(Equation {
        range,
        display: equation.block(),
    })
}

fn reject_cloze_braces(body: &SyntaxNode) -> Result<(), String> {
    let text = body.full_text();
    if text.contains("{{") || text.contains("}}") {
        return Err(String::from(
            "cloze braces cannot be inside math: keep each marker outside the $ signs",
        ));
    }
    Ok(())
}

fn reject_typst_code(body: &SyntaxNode) -> Result<(), String> {
    if unsafe_code(body) {
        return Err(String::from(
            "Typst code is not allowed in math: remove the # expression",
        ));
    }
    if contains(body, SyntaxKind::Error) {
        return Err(String::from("unsupported or invalid Typst math"));
    }
    Ok(())
}

fn unsafe_code(node: &SyntaxNode) -> bool {
    let children: Vec<&SyntaxNode> = node.children().collect();
    for (index, child) in children.iter().enumerate() {
        let hash = child.kind() == SyntaxKind::Hash;
        let literal = hash
            && named_augment(node)
            && next_content(&children, index)
                .is_some_and(|sibling| sibling.kind() == SyntaxKind::Int);
        if hash && !literal {
            return true;
        }
        if !hash && unsafe_code(child) {
            return true;
        }
    }
    false
}

fn named_augment(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::Named
        && node
            .children()
            .find(|child| !child.kind().is_trivia())
            .is_some_and(|child| {
                child.kind() == SyntaxKind::Ident
                    && child.leaf_text().as_str() == "augment"
            })
}

fn next_content<'a>(
    children: &[&'a SyntaxNode],
    index: usize,
) -> Option<&'a SyntaxNode> {
    children
        .get(index.saturating_add(1)..)?
        .iter()
        .copied()
        .find(|sibling| !sibling.kind().is_trivia())
}

fn contains(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    if node.kind() == kind {
        return true;
    }
    node.children().any(|child| contains(child, kind))
}

fn tag_ranges(field: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(window) = field.get(cursor..) {
        let Some(offset) = window.find('<') else {
            break;
        };
        let start = cursor.saturating_add(offset);
        let rest = field.get(start..).unwrap_or_default();
        let opens_a_tag = rest.chars().nth(1).is_some_and(|next| {
            next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?')
        });
        if !opens_a_tag {
            cursor = start.saturating_add(1);
            continue;
        }
        let Some(end) = rest.find('>') else {
            break;
        };
        let body = rest.get(1..end).unwrap_or_default();
        if !looks_like_tag(body) {
            cursor = start.saturating_add(1);
            continue;
        }
        let stop = start.saturating_add(end).saturating_add(1);
        ranges.push(start..stop);
        cursor = stop;
    }
    ranges
}

fn looks_like_tag(body: &str) -> bool {
    if body.contains('<') {
        return false;
    }
    let marker = usize::from(body.starts_with('/') || body.starts_with('!'));
    let after_marker = body.get(marker..).unwrap_or_default();
    let name: String = after_marker
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    if name.is_empty() {
        return false;
    }
    let Some(rest) = after_marker.get(name.len()..) else {
        return false;
    };
    let trimmed = rest.trim();
    trimmed.is_empty() || trimmed == "/" || rest.contains('=')
}

fn inside(ranges: &[Range<usize>], at: usize) -> bool {
    ranges.iter().any(|range| range.contains(&at))
}

fn reject_stray_dollars(
    field: &str,
    equations: &[Equation],
    tags: &[Range<usize>],
) -> Result<(), String> {
    for (index, byte) in field.bytes().enumerate() {
        if byte != b'$' {
            continue;
        }
        if equations
            .iter()
            .any(|equation| equation.range.contains(&index))
        {
            continue;
        }
        if inside(tags, index) {
            continue;
        }
        let escaped = index
            .checked_sub(1)
            .and_then(|before| field.as_bytes().get(before))
            == Some(&b'\\');
        if escaped {
            continue;
        }
        return Err(String::from(
            "a $ outside math: escape it as \\$ or close the math span",
        ));
    }
    Ok(())
}
