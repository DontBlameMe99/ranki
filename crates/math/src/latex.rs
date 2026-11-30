//! Stored LaTeX spans read back into Typst so a field can be edited.

use std::ops::Range;

/// Anki's math delimiters, matching `crate::card_view::markup`.
const DELIMITERS: [(&str, &str, bool); 3] = [
    ("\\(", "\\)", false),
    ("\\[", "\\]", true),
    ("$$", "$$", true),
];

/// The first delimiter starting at or after a cursor.
struct Opening {
    at: usize,
    open: &'static str,
    close: &'static str,
    display: bool,
}

struct Span {
    range: Range<usize>,
    body: String,
    display: bool,
}

/// Rewrites stored LaTeX math as Typst math for editing.
///
/// Returns `None` when the field needs a fallback: the LaTeX does not map to
/// Typst math without loss, or a bare `$` in the field would be re-read as
/// Typst math and change the field.
pub fn to_typst(field: &str) -> Option<String> {
    let spans = spans(field);
    if spans.is_empty() {
        return (!field.contains('$')).then(|| field.to_owned());
    }
    let mut output = String::with_capacity(field.len());
    let mut cursor = 0usize;
    for span in &spans {
        let outside = field.get(cursor..span.range.start)?;
        if outside.contains('$') {
            return None;
        }
        output.push_str(outside);
        output.push_str(&typst_span(span)?);
        cursor = span.range.end;
    }
    let tail = field.get(cursor..)?;
    if tail.contains('$') {
        return None;
    }
    output.push_str(tail);
    Some(output)
}

/// One stored span as a Typst equation, or `None` when it does not round trip.
fn typst_span(span: &Span) -> Option<String> {
    let result = tylax::latex_math_to_typst_with_diagnostics(&span.body);
    if !result.warnings.is_empty() {
        return None;
    }
    let raw = result.output.trim();
    if raw.is_empty() || raw.contains(['#', '$']) {
        return None;
    }
    let body = tighten_scripts(raw);
    if span.display {
        return Some(format!("$ {body} $"));
    }
    let mut equation = String::with_capacity(body.len().saturating_add(2));
    equation.push('$');
    equation.push_str(&body);
    equation.push('$');
    Some(equation)
}

/// Drops the brackets Tylax adds around a one-character script.
///
/// `x^(2)` and `x^2` mean the same thing in Typst math, and the bare form is
/// what an author writes.
fn tighten_scripts(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut copied = 0usize;
    let mut cursor = 0usize;
    while let Some(window) = latex.get(cursor..) {
        if let Some(tight) = tight_script(window) {
            output.push_str(latex.get(copied..cursor).unwrap_or_default());
            output.push_str(&tight);
            // The pattern is four ASCII characters: marker, bracket, letter.
            cursor = cursor.saturating_add(4);
            copied = cursor;
            continue;
        }
        let Some(next) = window.chars().next() else {
            break;
        };
        cursor = cursor.saturating_add(next.len_utf8());
    }
    output.push_str(latex.get(copied..).unwrap_or_default());
    output
}

/// `^(c)` as `^c` when the script is a single ASCII character.
fn tight_script(window: &str) -> Option<String> {
    let mut chars = window.chars();
    let marker = chars.next()?;
    if !matches!(marker, '^' | '_') || chars.next()? != '(' {
        return None;
    }
    let script = chars.next()?;
    if !script.is_ascii_alphanumeric() || chars.next()? != ')' {
        return None;
    }
    Some(format!("{marker}{script}"))
}

fn spans(field: &str) -> Vec<Span> {
    let mut found = Vec::new();
    let mut cursor = 0usize;
    while let Some(opening) = next_opening(field, cursor) {
        let body_start = opening.at.saturating_add(opening.open.len());
        let Some(body) = field.get(body_start..) else {
            break;
        };
        let Some(offset) = body.find(opening.close) else {
            break;
        };
        let end = body_start.saturating_add(offset);
        found.push(Span {
            range: opening.at..end.saturating_add(opening.close.len()),
            body: body.get(..offset).unwrap_or_default().to_owned(),
            display: opening.display,
        });
        cursor = end.saturating_add(opening.close.len());
    }
    found
}

fn next_opening(field: &str, cursor: usize) -> Option<Opening> {
    let rest = field.get(cursor..)?;
    let mut best: Option<Opening> = None;
    for (open, close, display) in DELIMITERS {
        let Some(at) = rest.find(open) else {
            continue;
        };
        if best.as_ref().is_some_and(|known| known.at <= at) {
            continue;
        }
        best = Some(Opening {
            at: cursor.saturating_add(at),
            open,
            close,
            display,
        });
    }
    best
}
