//! Typst math spans read from a note field and converted to storage LaTeX.

use std::ops::Range;

use tylax::T2LOptions;
use typst_syntax::ast::AstNode;
use typst_syntax::{SyntaxKind, SyntaxNode, ast};

use crate::cloze_signature;
use crate::gate::{check_mathjax, mask_text_bodies};
use crate::latex::NAMED_COMMANDS;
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
    let result =
        tylax::typst_to_latex_with_diagnostics(&set_notation(source), &options);
    if let Some(warning) = result.warnings.first() {
        return Err(format!("unsupported Typst math: {}", warning.message));
    }
    let converted = unwrap_math(result.output.trim());
    let flat = flatten(converted);
    if flat.is_empty() {
        return Err(String::from("math is empty after conversion"));
    }
    let latex = align_rows(&repaired(&flat));
    check_mathjax(&latex)?;
    let (open, close) = if equation.display {
        ("\\[", "\\]")
    } else {
        ("\\(", "\\)")
    };
    Ok(format!("{open}{latex}{close}"))
}

/// Reads `\set{...}` and `\Set{...}` as the braced set a LaTeX note writes.
///
/// Typst has no such escape, so it reads the backslash as one letter and
/// leaves `et` beside it, and a set written that way would reach the note as
/// letters and a brace group. The braces are what the author draws either way,
/// and a set kept inside a quoted string is text and stays as typed.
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
