//! Typst math spans read from a note field and converted to storage LaTeX.

use std::mem::take;
use std::ops::Range;

use tylax::T2LOptions;
use typst_syntax::ast::AstNode;
use typst_syntax::{SyntaxKind, SyntaxNode, ast};

use crate::cloze_signature;
use crate::gate::{check_mathjax, mask_text_bodies};
use crate::latex::NAMED_COMMANDS;
use crate::matrix::parenthesized;
use crate::tylax_idents;

/// One Typst equation found in a field.
struct Equation {
    range: Range<usize>,
    display: bool,
}

/// Converts the Typst math spans in one field into Anki LaTeX spans.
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
    let text = typst_repairs(source);
    let result = tylax::typst_to_latex_with_diagnostics(&text, &options);
    if let Some(warning) = result.warnings.first() {
        return Err(format!("unsupported Typst math: {}", warning.message));
    }
    let converted = unwrap_math(result.output.trim());
    let flat = flatten(converted);
    if flat.is_empty() {
        return Err(String::from("math is empty after conversion"));
    }
    // A matrix stores the parentheses a matrix draws, unless the author
    // bracketed it in the source.
    let latex = align_rows(&parenthesized(&repaired(&flat)));
    check_mathjax(&latex)?;
    let (open, close) = if equation.display {
        ("\\[", "\\]")
    } else {
        ("\\(", "\\)")
    };
    Ok(format!("{open}{latex}{close}"))
}

/// The Typst source `Tylax` reads as the math the author drew.
///
/// `Tylax` reads a few constructs as something else, and every repair here is
/// one of those. A quoted string is text, so none of them touch it.
fn typst_repairs(source: &str) -> String {
    delimiter_names(&call_repairs(&set_notation(source)))
}

/// Reads `\set{...}` and `\Set{...}` as the braced set a LaTeX note writes.
///
/// Typst has no such escape, so it reads the backslash as one letter and
/// leaves `et` beside it, and a set written that way would reach the note as
/// letters and a brace group. The braces are what the author draws either way.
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

/// What follows `\set{` or `\Set{` at the start of a source span.
fn braces_after_set(source: &str) -> Option<&str> {
    ["set", "Set"].into_iter().find_map(|name| {
        source
            .strip_prefix('\\')?
            .strip_prefix(name)?
            .strip_prefix('{')?;
        source.get(name.len().saturating_add(2)..)
    })
}

/// Reads the calls `Tylax` draws as something else.
///
/// Typst draws `mat(...)` with parentheses and `vec(...)` as one column of
/// them, and `Tylax` writes the first as a bare `matrix` and the second as the
/// `vec` accent. The other calls here lose their content or their glyph.
fn call_repairs(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some((name, at)) = next_call(rest) {
        output.push_str(rest.get(..at).unwrap_or_default());
        let open = rest
            .get(at.saturating_add(name.len())..)
            .unwrap_or_default();
        let Some(end) = closing_paren(open) else {
            output.push_str(rest.get(at..).unwrap_or_default());
            return output;
        };
        let inner = call_repairs(open.get(1..end).unwrap_or_default());
        output.push_str(&call_text(name, &inner));
        rest = open.get(end.saturating_add(1)..).unwrap_or_default();
    }
    output.push_str(rest);
    output
}

/// The next repaired call outside a quoted string, with its index.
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

/// Whether the whole call of `name` starts at `at`.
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

/// The byte length of the quoted string at the start of `source`.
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

/// Whether a character continues a Typst identifier.
const fn is_name_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.')
}

/// The parentheses Typst draws a matrix or a vector in by default.
const DEFAULT_DELIMITER: &str = "\"(\"";

/// The calls `call_text` reads.
const CALLS: [&str; 6] = ["mat", "vec", "serif", "scr", "class", "primes"];

/// One repaired call, as the call the note stores its math from.
fn call_text(name: &str, inner: &str) -> String {
    let keep = || format!("{name}({inner})");
    let parts = arguments(inner);
    let value = |index: usize| parts.get(index).map(|part| part.trim());
    match name {
        // The one argument of `primes` is how many primes it draws, and Typst
        // reads a count as code when it is written with a leading `#`.
        "primes" => value(0)
            .map(|count| count.strip_prefix('#').unwrap_or(count))
            .and_then(|count| {
                count.parse::<usize>().ok().filter(|parsed| *parsed <= 100)
            })
            .map_or_else(keep, |count| "'".repeat(count)),
        // The class only spaces the content, so the content is what draws. The
        // class comes first and the content second.
        "class" => value(1).map_or_else(keep, str::to_owned),
        // Typst's serif family is the one math already uses, and the call is
        // what groups its content, so the italic form carries both.
        "serif" => format!("italic({inner})"),
        "scr" => format!("cal({inner})"),
        "vec" => vector_text(&parts),
        _ => matrix_text(inner, &parts),
    }
}

/// A matrix call with the delimiters Typst draws it in.
fn matrix_text(inner: &str, parts: &[String]) -> String {
    match delim(parts) {
        Some(_) => format!("mat({inner})"),
        None => format!("mat(delim: {DEFAULT_DELIMITER}, {inner})"),
    }
}

/// A vector as the one-column matrix Typst draws.
fn vector_text(parts: &[String]) -> String {
    let rows: Vec<&str> = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty() && !part.starts_with("delim:"))
        .collect();
    if rows.is_empty() {
        return format!("mat(delim: {DEFAULT_DELIMITER})");
    }
    let chosen = delim(parts).unwrap_or(DEFAULT_DELIMITER);
    format!("mat(delim: {chosen}, {})", rows.join("; "))
}

/// The `delim:` value one call carries, if any.
fn delim(parts: &[String]) -> Option<&str> {
    parts
        .iter()
        .find_map(|part| part.trim().strip_prefix("delim:").map(str::trim))
        .filter(|value| !value.is_empty())
}

/// The top-level arguments of a call, without their separators.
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

/// The index of the `)` that closes a call, given the text from its `(`.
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

/// Reads the Typst names of delimiters `Tylax` drops as the characters.
///
/// `bracket.l` and its neighbors stand for the delimiters themselves, which the
/// permissive parser of a note field cannot read: they reach the card as
/// letters or disappear.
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

/// Copies the identifier at the start of `source` as what it names.
///
/// Returns the byte length of the identifier.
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

/// The Typst names that stand for a delimiter, with the character each draws.
const DELIMITER_NAMES: [(&str, &str); 4] = [
    ("paren.l", "("),
    ("paren.r", ")"),
    ("bracket.l", "["),
    ("bracket.r", "]"),
];

/// One delimiter character, as the value a call reads when it names one.
///
/// A bare bracket after `delim:` would open a content block, so the value is
/// quoted there, and text that merely follows the word `delim:` stays as it is.
fn push_delimiter(output: &mut String, replacement: &str) {
    if output.trim_end().ends_with("delim:") {
        output.push('"');
        output.push_str(replacement);
        output.push('"');
        return;
    }
    output.push_str(replacement);
}

/// Puts back the math behind identifiers `Tylax` leaves as literal letters.
///
/// It writes `subsetneq` for `\subsetneq` and then reads that word as text, so
/// the span would lose the relation. Each word in the table is math that the
/// editor already spells that way, and a word outside the table is left alone
/// so typed text stays text.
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

/// Byte length of the identifier at the start of `latex`.
fn identifier_length(latex: &str) -> usize {
    latex
        .chars()
        .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '.')
        .count()
}

/// Copies one control sequence, with the argument whose text must stay text.
fn keep_command<'a>(latex: &'a str, output: &mut String) -> &'a str {
    let Some(after) = latex.get(1..) else {
        output.push('\\');
        return "";
    };
    let length = after.chars().take_while(char::is_ascii_alphabetic).count();
    let command = latex.get(..length.saturating_add(1)).unwrap_or(latex);
    output.push_str(command);
    let rest = latex.get(command.len()..).unwrap_or("");
    if length > 0 && NAMED_COMMANDS.contains(&command.get(1..).unwrap_or("")) {
        let (argument, tail) = brace_group(rest);
        output.push_str(argument);
        return tail;
    }
    rest
}

/// The next brace group, braces included, and what follows it.
fn brace_group(latex: &str) -> (&str, &str) {
    if !latex.starts_with('{') {
        return ("", latex);
    }
    let mut depth = 0usize;
    for (index, character) in latex.char_indices() {
        depth = brace_depth(depth, character);
        if depth == 0 {
            let end = index.saturating_add(1);
            return (
                latex.get(..end).unwrap_or(latex),
                latex.get(end..).unwrap_or(""),
            );
        }
    }
    (latex, "")
}

/// The depth inside one brace group after `character`.
const fn brace_depth(depth: usize, character: char) -> usize {
    match character {
        '{' => depth.saturating_add(1),
        '}' => depth.saturating_sub(1),
        _ => depth,
    }
}

/// Folds a multi-line span onto one line.
///
/// A TikZ-free note field cannot hold a raw newline, and Typst writes a line
/// break as `\`, which is LaTeX's `\\` row break. Existing `\\` row breaks are
/// normalized first so only a lone backslash gains a second one.
fn flatten(latex: &str) -> String {
    let normalized = latex.replace("\r\n", "\n");
    let paired = normalized.replace("\\\\\n", "\\\\ ");
    let broken = paired.replace("\\\n", "\\\\ ");
    escape_text(&escape_percent(
        &broken.split_whitespace().collect::<Vec<_>>().join(" "),
    ))
}

/// Escapes the characters TeX reads as markup inside `\text{...}`.
///
/// Typst draws `#`, `&` and `_`, and an unescaped one ends the text or opens a
/// parameter, so the span would not draw at all.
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

/// Escapes a percent sign, which TeX reads as a comment.
///
/// Typst draws `%`, so `$50%$` is a percent, and the stored LaTeX has to say
/// `50\%` or `MathJax` drops the rest of the span.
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

/// Escapes the markup TeX reads inside `\text{...}`.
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

/// Gives a bare alignment point an environment to belong to.
///
/// Typst aligns on `&` without one, and `MathJax` reports a misplaced
/// alignment tab outside an environment, so the row becomes an `aligned`
/// block.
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

/// True when an alignment tab or a row break sits outside every environment.
///
/// Quoted text is masked first: `&` and `\\` inside `\text{...}` are content,
/// and a `\begin` inside it does not open a real environment.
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

/// Removes the delimiters Tylax adds around a math span.
fn unwrap_math(output: &str) -> &str {
    let opened = output.strip_prefix('$').unwrap_or(output).trim();
    let closed = opened.strip_suffix('$').unwrap_or(opened).trim();
    let bracketed = closed.strip_prefix("\\[").unwrap_or(closed);
    bracketed.strip_suffix("\\]").unwrap_or(bracketed).trim()
}

/// Collects every Typst equation in a field, in source order.
///
/// A `$` inside an HTML tag belongs to that tag, not to the field's text, so it
/// is not math and never becomes a diagnosed span.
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

/// Collected equations plus the tag ranges that are never math.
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
        let length = node.clone().into_text().len();
        *cursor = (*cursor).saturating_add(length);
        if !inside(scan.tags, start) {
            scan.found.push(read_equation(node, start..*cursor)?);
        }
        return Ok(());
    }
    if node.children().len() == 0 {
        *cursor = (*cursor).saturating_add(node.clone().into_text().len());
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
    if body.clone().into_text().trim().is_empty() {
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

/// Rejects cloze braces inside math, which move a marker when the field is
/// read back by Anki.
fn reject_cloze_braces(body: &SyntaxNode) -> Result<(), String> {
    let text = body.clone().into_text();
    if text.contains("{{") || text.contains("}}") {
        return Err(String::from(
            "cloze braces cannot be inside math: keep each marker outside the $ signs",
        ));
    }
    Ok(())
}

/// Rejects Typst code inside math, which runs during conversion and can drop
/// content without a warning.
fn reject_typst_code(body: &SyntaxNode) -> Result<(), String> {
    if contains(body, SyntaxKind::Hash) {
        return Err(String::from(
            "Typst code is not allowed in math: remove the # expression",
        ));
    }
    if contains(body, SyntaxKind::Error) {
        return Err(String::from("unsupported or invalid Typst math"));
    }
    Ok(())
}

fn contains(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    if node.kind() == kind {
        return true;
    }
    node.children().any(|child| contains(child, kind))
}

/// Byte ranges of HTML tags, whose attribute values are never math.
///
/// A `<` only starts a tag when a letter, `/`, `!`, or `?` follows it and a `>`
/// closes it on the same field, so `x < 5` stays prose.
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

/// A tag body is a name, a closer, or a name with `key="value"` attributes.
///
/// `x<y and $a$>z` is math around a comparison, not a tag, because its body
/// holds neither `=` nor a closing slash, so its `$` still converts.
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

/// Rejects a `$` that the parser did not read as math, so no math is dropped.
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
