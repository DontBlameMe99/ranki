use std::ops::Range;

use crate::glyphs::mathjax_glyph;
use crate::is_name_char;
use crate::scan::balanced_group_end;
use crate::typst::to_storage as typst_to_storage;

const DELIMITERS: [(&str, &str, bool); 2] =
    [("\\(", "\\)", false), ("\\[", "\\]", true)];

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

fn typst_span(span: &Span) -> Option<String> {
    let equation = converted(&span.body, span.display)?;
    round_trips(&span.body, &equation).then_some(equation)
}

fn converted(body: &str, display: bool) -> Option<String> {
    let result = tylax::latex_math_to_typst_with_diagnostics(body);
    if !result.warnings.is_empty() {
        return None;
    }
    let named = text_elements(&delimiter_written(wrapper_stripped(
        &environment_markers(result.output.trim()),
    )));
    let raw = math_elements(&named);
    if raw.is_empty()
        || has_unsafe(&raw)
        || raw.contains("/*")
        || raw.contains("//")
    {
        return None;
    }
    let body = trim_braces(&tighten_scripts(&raw));
    Some(if display {
        format!("$ {body} $")
    } else {
        format!("${body}$")
    })
}

fn round_trips(body: &str, equation: &str) -> bool {
    let Ok(field) = typst_to_storage(equation) else {
        return false;
    };
    let converted = stored_body(&field).unwrap_or_default();
    same_math(body, converted)
}

fn stored_body(field: &str) -> Option<&str> {
    let trimmed = field.trim();
    for (open, close) in [("\\(", "\\)"), ("\\[", "\\]")] {
        if let Some(rest) = trimmed.strip_prefix(open) {
            return rest.strip_suffix(close);
        }
    }
    None
}

pub const NAMED_COMMANDS: &[&str] = &[
    "operatorname",
    "mathrm",
    "mathbb",
    "mathbf",
    "mathit",
    "mathcal",
    "mathfrak",
    "mathscr",
    "mathsf",
    "mathtt",
    "boldsymbol",
    "bm",
    "mathbbm",
    "mathbold",
    "text",
    "textnormal",
    "textup",
    "textbf",
    "textit",
    "texttt",
    "textsf",
    "textrm",
    "mbox",
    "hbox",
];

const FUNCTION_COMMANDS: &[&str] = &[
    "Pr", "hom", "arg", "det", "gcd", "deg", "dim", "ker", "exp", "log", "ln",
    "lg", "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos",
    "arctan", "sinh", "cosh", "tanh", "coth", "max", "min", "sup", "inf",
    "lim", "limsup", "liminf", "mod", "bmod",
];

const ALIASES: &[(&str, &str)] = &[
    ("dfrac", "frac"),
    ("tfrac", "frac"),
    ("cfrac", "frac"),
    ("nicefrac", "frac"),
    ("sfrac", "frac"),
    ("bar", "overline"),
    ("hat", "widehat"),
    ("Join", "bowtie"),
    ("tilde", "widetilde"),
    ("vec", "overrightarrow"),
    ("dots", "ldots"),
    ("dotsc", "ldots"),
    ("bm", "mathbf"),
    ("boldsymbol", "mathbf"),
    ("matrix", "pmatrix"),
    ("smallmatrix", "pmatrix"),
    ("split", "aligned"),
    ("gather", "aligned"),
    ("gathered", "aligned"),
    ("alignedat", "aligned"),
    ("eqnarray", "aligned"),
    ("align", "aligned"),
    ("alignat", "aligned"),
    ("varnothing", "emptyset"),
    ("textnormal", "text"),
    ("textup", "text"),
    ("textsl", "text"),
    ("textsc", "text"),
];

const LAYOUT_COMMANDS: &[&str] = &[
    "left",
    "right",
    "middle",
    "big",
    "Big",
    "bigg",
    "Bigg",
    "bigl",
    "bigr",
    "Bigl",
    "Bigr",
    "biggl",
    "biggr",
    "Biggl",
    "Biggr",
    "displaystyle",
    "textstyle",
    "scriptstyle",
    "scriptscriptstyle",
    "limits",
    "nolimits",
    "hspace",
    "hskip",
    "hfill",
    "kern",
    "mkern",
    "mspace",
    "thinspace",
    "medspace",
    "thickspace",
    "negthinspace",
    "negmedspace",
    "negthickspace",
    "enspace",
    "space",
    "nobreakspace",
    "quad",
    "qquad",
    "mathstrut",
    "smash",
];

fn same_math(left: &str, right: &str) -> bool {
    drawn(&without_script_markers(left))
        == drawn(&without_script_markers(right))
}

fn without_script_markers(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(character) = rest.chars().next() {
        if character != '\\' {
            output.push(character);
            rest = rest.get(character.len_utf8()..).unwrap_or("");
            continue;
        }
        output.push('\\');
        let after = rest.get(1..).unwrap_or("");
        let found = ["overbrace", "underbrace"]
            .into_iter()
            .find(|name| after.starts_with(name));
        let Some(label) = found else {
            rest = after;
            continue;
        };
        output.push_str(label);
        let named = after.get(label.len()..).unwrap_or("");
        let (argument, after_argument) = group(named);
        output.push_str(argument);
        let tail = after_argument.trim_start();
        rest = tail.strip_prefix(['^', '_']).unwrap_or(tail);
    }
    output.push_str(rest);
    output
}

fn drawn(latex: &str) -> String {
    let mut output = String::new();
    let mut rest = latex;
    while let Some(character) = rest.chars().next() {
        if character == '\\' {
            rest = command(rest, &mut output);
            continue;
        }
        if !character.is_whitespace() && !matches!(character, '{' | '}') {
            output.push(character);
        }
        rest = rest.get(character.len_utf8()..).unwrap_or("");
    }
    output
}

fn command<'a>(latex: &'a str, output: &mut String) -> &'a str {
    let Some(after) = latex.get(1..) else {
        return "";
    };
    let word: String = after
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    if word.is_empty() {
        let Some(symbol) = after.chars().next() else {
            return "";
        };
        let rest = after.get(symbol.len_utf8()..).unwrap_or("");
        match symbol {
            ',' | ';' | ':' | '!' | ' ' => {}
            '\\' => output.push('|'),
            '|' => output.push('\u{2016}'),
            _ => output.push(symbol),
        }
        return rest;
    }
    let rest = after.get(word.len()..).unwrap_or("");
    let name = alias(&word);
    if LAYOUT_COMMANDS.contains(&word.as_str()) {
        return rest;
    }
    if FUNCTION_COMMANDS.contains(&name) {
        output.push_str("fn:");
        output.push_str(name);
        return rest;
    }
    if word == "substack" {
        output.push_str("env:aligned");
        return rest;
    }
    if word == "begin" || word == "end" {
        let trimmed = rest.trim_start();
        let Some(inner) = trimmed.strip_prefix('{') else {
            return rest;
        };
        let Some(close) = inner.find('}') else {
            return rest;
        };
        let environment = inner.get(..close).unwrap_or_default();
        output.push_str("env:");
        output.push_str(alias(environment));
        let after = inner.get(close.saturating_add(1)..).unwrap_or("");
        return after
            .trim_start()
            .strip_prefix('{')
            .map_or(after, |_| group(after.trim_start()).1);
    }
    let unstarred = rest.strip_prefix('*').unwrap_or(rest);
    if matches!(name, "text" | "mbox" | "hbox") {
        let (argument, after) = group(rest);
        output.push_str("fn:");
        output.push_str(name);
        output.push(':');
        output.push_str(&unescaped(argument.trim()));
        return after;
    }
    if NAMED_COMMANDS.contains(&name) || word == "operatorname" {
        let (argument, after) = group(unstarred);
        output.push_str("fn:");
        if word != "operatorname" {
            output.push_str(name);
            output.push(':');
        }
        output.push_str(&drawn(argument));
        return after;
    }
    if matches!(name, "set" | "Set") {
        return braced(rest, output);
    }
    if let Some(glyph) = mathjax_glyph(name) {
        output.push(glyph);
    } else {
        output.push_str("cmd:");
        output.push_str(name);
    }
    rest
}

fn braced<'a>(rest: &'a str, output: &mut String) -> &'a str {
    let (argument, after) = group(rest);
    output.push('{');
    output.push_str(&drawn(argument));
    output.push('}');
    after
}

fn alias(name: &str) -> &str {
    ALIASES
        .iter()
        .find(|(from, _)| *from == name)
        .map_or(name, |(_, to)| *to)
}

fn group(latex: &str) -> (&str, &str) {
    let trimmed = latex.trim_start();
    let Some(inner) = trimmed.strip_prefix('{') else {
        return ("", latex);
    };
    let Some(past) = balanced_group_end(inner, 0, false) else {
        return (inner, "");
    };
    (
        inner.get(..past.saturating_sub(1)).unwrap_or_default(),
        inner.get(past..).unwrap_or_default(),
    )
}

fn text_elements(latex: &str) -> String {
    const MARKER: &str = "#text[";
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(start) = rest.find(MARKER) {
        let (before, from) = rest.split_at(start);
        output.push_str(before);
        let Some(after) = from.get(MARKER.len()..) else {
            output.push_str(from);
            return output;
        };
        let Some(end) = after.find(']') else {
            output.push_str(from);
            return output;
        };
        let content = after.get(..end).unwrap_or_default();
        let whole =
            from.get(..MARKER.len().saturating_add(end).saturating_add(1));
        let simple = !content.contains(['[', ']', '"', '$'])
            && content.char_indices().all(|(index, character)| {
                character != '\\'
                    || content.get(index.saturating_add(1)..).is_some_and(
                        |rest| rest.starts_with(['%', '&', '#', '_']),
                    )
            });
        if !simple {
            output.push_str(whole.unwrap_or(from));
            rest = after.get(end.saturating_add(1)..).unwrap_or("");
            continue;
        }
        output.push('"');
        output.push_str(&unescaped(content));
        output.push('"');
        rest = after.get(end.saturating_add(1)..).unwrap_or("");
    }
    output.push_str(rest);
    output
}

fn has_unsafe(latex: &str) -> bool {
    let mut quoted = false;
    let mut escaped = false;
    for character in latex.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '#' | '$' if !quoted => return true,
            _ => {}
        }
    }
    false
}

fn unescaped(content: &str) -> String {
    let mut output = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(character) = rest.chars().next() {
        if character == '\\'
            && rest
                .get(1..)
                .is_some_and(|tail| tail.starts_with(['%', '&', '#', '_']))
        {
            rest = rest.get(1..).unwrap_or("");
            continue;
        }
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or("");
    }
    output
}

fn environment_markers(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(start) = rest.find("/*") {
        let (before, from) = rest.split_at(start);
        output.push_str(before);
        let Some(after) = from.get(2..) else {
            output.push_str(from);
            return output;
        };
        let Some(end) = after.find("*/") else {
            output.push_str(from);
            return output;
        };
        let inner = after.get(..end).unwrap_or_default().trim();
        if inner.starts_with("Begin ") || inner.starts_with("End ") {
            output.push(' ');
        } else {
            output.push_str(from.get(..end.saturating_add(4)).unwrap_or(from));
        }
        rest = after.get(end.saturating_add(2)..).unwrap_or("");
    }
    output.push_str(rest);
    output
}

fn math_elements(latex: &str) -> String {
    const ELEMENTS: &[(&str, &str)] =
        &[("#underline[", "underline("), ("#overline[", "overline(")];
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    'elements: while let Some((at, marker, command)) = ELEMENTS
        .iter()
        .filter_map(|(marker, command)| {
            Some((rest.find(marker)?, *marker, *command))
        })
        .min_by_key(|(at, _, _)| *at)
    {
        let (before, from) = rest.split_at(at);
        output.push_str(before);
        let Some(after) = from.get(marker.len()..) else {
            output.push_str(from);
            break;
        };
        let close = "]";
        let Some(end) = after.find(close) else {
            output.push_str(from);
            break;
        };
        let content = after.get(..end).unwrap_or_default();
        if content.contains(['[', ']', '$', '#']) {
            output.push_str(
                from.get(
                    ..marker
                        .len()
                        .saturating_add(end)
                        .saturating_add(close.len()),
                )
                .unwrap_or(from),
            );
            rest = after.get(end.saturating_add(close.len())..).unwrap_or("");
            continue;
        }
        let Ok(field) = typst_to_storage(&format!("${content}$")) else {
            output.push_str(from.get(..end).unwrap_or(from));
            break 'elements;
        };
        let Some(body) = stored_body(&field) else {
            output.push_str(from.get(..end).unwrap_or(from));
            break 'elements;
        };
        output.push_str(command);
        output.push_str(body);
        output.push(')');
        rest = after.get(end.saturating_add(close.len())..).unwrap_or("");
    }
    output.push_str(rest);
    output
}

fn delimiter_written(latex: &str) -> String {
    const CALL: &str = "mat(";
    const NONE: &str = "delim: #none";
    let mut output = String::with_capacity(latex.len());
    let mut cursor = 0usize;
    while let Some(offset) =
        latex.get(cursor..).and_then(|rest| rest.find(CALL))
    {
        let at = cursor.saturating_add(offset);
        output.push_str(latex.get(cursor..at).unwrap_or_default());
        output.push_str(CALL);
        let arguments = at.saturating_add(CALL.len());
        cursor = arguments;
        if !latex.get(arguments..).unwrap_or_default().starts_with(NONE) {
            continue;
        }
        cursor = arguments.saturating_add(NONE.len());
        if delimited(latex, at) {
            output.push_str("delim: none");
        } else {
            cursor = after_comma(latex, cursor);
        }
    }
    output.push_str(latex.get(cursor..).unwrap_or_default());
    output
}

const DELIMITER_CHARS: [&str; 4] = ["(", "[", "{", "|"];

const DELIMITER_NAMES: &[&str] = &[
    "paren.l",
    "bracket.l",
    "brace.l",
    "bar.v",
    "bar.v.double",
    "chevron.l",
    "angle.l",
    "floor.l",
    "ceil.l",
];

fn delimited(latex: &str, at: usize) -> bool {
    let before = latex.get(..at).unwrap_or_default().trim_end();
    if DELIMITER_NAMES.iter().any(|name| before.ends_with(name)) {
        return true;
    }
    let Some(head) = DELIMITER_CHARS
        .into_iter()
        .find_map(|delimiter| before.strip_suffix(delimiter))
    else {
        return false;
    };
    !head.chars().next_back().is_some_and(is_name_char)
}

fn after_comma(latex: &str, cursor: usize) -> usize {
    let rest = latex.get(cursor..).unwrap_or_default();
    let Some(tail) = rest.strip_prefix(',') else {
        return cursor;
    };
    cursor
        .saturating_add(1)
        .saturating_add(tail.len().saturating_sub(tail.trim_start().len()))
}

fn wrapper_stripped(latex: &str) -> &str {
    let trimmed = latex.trim();
    for (open, close) in [("\\[", "\\]"), ("$", "$")] {
        if let Some(rest) = trimmed.strip_prefix(open)
            && let Some(body) = rest.strip_suffix(close)
        {
            return body.trim();
        }
    }
    trimmed
}

fn trim_braces(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(character) = rest.chars().next() {
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or("");
        rest = trimmed_after(character, rest);
    }
    output
}

fn trimmed_after(character: char, rest: &str) -> &str {
    let trimmed = rest.trim_start();
    if matches!(character, '{' | '}') || trimmed.starts_with('}') {
        return trimmed;
    }
    rest
}

fn tighten_scripts(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut copied = 0usize;
    let mut cursor = 0usize;
    while let Some(window) = latex.get(cursor..) {
        if let Some(tight) = tight_script(window) {
            output.push_str(latex.get(copied..cursor).unwrap_or_default());
            output.push_str(&tight);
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
