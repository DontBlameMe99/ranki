use crate::brace_close;
use crate::scan::control_word;
use crate::skip_spaces;
const BARE: [&str; 2] = ["matrix", "smallmatrix"];

const OPENERS: &[&str] = &[
    "(",
    "[",
    "\\{",
    "|",
    "\\|",
    "\\lparen",
    "\\lbrack",
    "\\lbrace",
    "\\langle",
    "\\lvert",
    "\\lVert",
    "\\vert",
    "\\Vert",
    "\\lgroup",
    "\\lfloor",
    "\\lceil",
    "\\ulcorner",
    "\\lmoustache",
];

pub fn parenthesized(latex: &str) -> String {
    let mut output = String::with_capacity(latex.len());
    let mut drawn: Vec<bool> = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = latex.get(cursor..) {
        let Some(offset) = rest.find('\\') else {
            output.push_str(rest);
            break;
        };
        let at = cursor.saturating_add(offset);
        output.push_str(latex.get(cursor..at).unwrap_or_default());
        let (end, replacement) = step(latex, at, &mut drawn);
        cursor = end;
        if let Some(text) = replacement {
            output.push_str(text);
        } else {
            output.push_str(latex.get(at..end).unwrap_or_default());
        }
    }
    output
}

fn step(
    latex: &str,
    at: usize,
    drawn: &mut Vec<bool>,
) -> (usize, Option<&'static str>) {
    let (name, next) = control_word(latex, at);
    if name == "text"
        && let Some(end) = group_end(latex, next)
    {
        return (end, None);
    }
    if !matches!(name, "begin" | "end") {
        return (next, None);
    }
    let Some((environment, end)) = braced(latex, next) else {
        return (next, None);
    };
    if !BARE.contains(&environment) {
        return (end, None);
    }
    let drawn_open = if name == "end" {
        drawn.pop().unwrap_or(false)
    } else {
        let open = !bracketed(latex, at);
        drawn.push(open);
        open
    };
    if !drawn_open {
        return (end, None);
    }
    let replacement = if name == "begin" {
        "\\begin{pmatrix}"
    } else {
        "\\end{pmatrix}"
    };
    (end, Some(replacement))
}

fn braced(latex: &str, cursor: usize) -> Option<(&str, usize)> {
    let start = skip_spaces(latex, cursor);
    let rest = latex.get(start..)?.strip_prefix('{')?;
    let close = rest.find('}')?;
    Some((
        rest.get(..close)?,
        start.saturating_add(close).saturating_add(2),
    ))
}

fn group_end(latex: &str, cursor: usize) -> Option<usize> {
    let start = skip_spaces(latex, cursor);
    let rest = latex.get(start..)?.strip_prefix('{')?;
    let offset = brace_close(rest)?;
    Some(start.saturating_add(offset).saturating_add(2))
}

fn bracketed(latex: &str, at: usize) -> bool {
    let before = latex.get(..at).unwrap_or_default().trim_end();
    OPENERS.iter().any(|opener| before.ends_with(opener))
}
