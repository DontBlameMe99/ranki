//! Anki ships `MathJax` 3.2 with mathtools and noerrors, without textmacros and without
//! $ delimiters. Reject generated LaTeX outside that subset.

use std::iter::repeat_n;

use crate::scan::control_word;
use crate::{ALLOWED_ENVIRONMENTS, REJECTED_COMMANDS};

pub fn check_mathjax(latex: &str) -> Result<(), String> {
    // A dollar stays rejected inside \text{...}: both scanners would read $$ there as a display delimiter.
    if latex.contains('$') {
        return Err(String::from(
            "math uses dollar delimiters; Anki only renders \\(...\\) and \\[...\\]",
        ));
    }
    if ["\\(", "\\)", "\\[", "\\]"]
        .iter()
        .any(|delimiter| latex.contains(delimiter))
    {
        return Err(String::from("math nests another math delimiter"));
    }
    if latex.contains(['\n', '\r']) {
        return Err(String::from(
            "math spans more than one line, which Anki will not render",
        ));
    }
    check_braces(latex)?;
    let scanned = mask_text_bodies(latex);
    if scanned.contains('#') {
        return Err(String::from("math contains Typst code"));
    }
    check_environments(&scanned)?;
    check_commands(&scanned)
}

fn check_braces(latex: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let mut escaped = false;
    for character in latex.chars() {
        depth = brace_step(character, &mut escaped, depth)?;
    }
    if depth == 0 {
        Ok(())
    } else {
        Err(String::from("math has an unbalanced brace"))
    }
}

fn brace_step(
    character: char,
    escaped: &mut bool,
    depth: usize,
) -> Result<usize, String> {
    if *escaped {
        *escaped = false;
        return Ok(depth);
    }
    match character {
        '\\' => {
            *escaped = true;
            Ok(depth)
        }
        '{' => Ok(depth.saturating_add(1)),
        '}' => depth
            .checked_sub(1)
            .ok_or_else(|| String::from("math has an unbalanced brace")),
        _ => Ok(depth),
    }
}

pub fn mask_text_bodies(latex: &str) -> String {
    let chars: Vec<char> = latex.chars().collect();
    let mut masked = String::with_capacity(latex.len());
    let mut index = 0usize;
    while let Some(character) = chars.get(index).copied() {
        let Some(end) = text_span_end(&chars, index) else {
            masked.push(character);
            index = index.saturating_add(1);
            continue;
        };
        masked.extend(repeat_n(' ', end.saturating_sub(index)));
        index = end;
    }
    masked
}

fn text_span_end(chars: &[char], index: usize) -> Option<usize> {
    let marker = ['\\', 't', 'e', 'x', 't', '{'];
    if chars.get(index..index.saturating_add(marker.len()))? != marker {
        return None;
    }
    let mut depth = 1usize;
    let mut cursor = index.saturating_add(marker.len());
    while let Some(character) = chars.get(cursor).copied() {
        if character == '{' {
            depth = depth.saturating_add(1);
        } else if character == '}' {
            depth = depth.saturating_sub(1);
        }
        cursor = cursor.saturating_add(1);
        if depth == 0 {
            return Some(cursor);
        }
    }
    None
}

fn check_commands(latex: &str) -> Result<(), String> {
    for command in commands(latex) {
        if REJECTED_COMMANDS.contains(&command.as_str()) {
            return Err(format!("\\{command} is not available in Anki math"));
        }
    }
    Ok(())
}

fn commands(latex: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = latex;
    while let Some(index) = rest.find('\\') {
        let (name, _) = control_word(rest, index);
        if name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            found.push(name.to_owned());
        }
        rest = rest.get(index.saturating_add(1)..).unwrap_or("");
    }
    found
}

fn check_environments(latex: &str) -> Result<(), String> {
    let mut open: Vec<&str> = Vec::new();
    let mut rest = latex;
    while let Some((index, opening)) = next_environment(rest) {
        let marker = if opening { "\\begin{" } else { "\\end{" };
        let tail = rest
            .get(index.saturating_add(marker.len())..)
            .unwrap_or_default();
        let Some(end) = tail.find('}') else {
            return Err(String::from("math has an unterminated environment"));
        };
        let name = tail.get(..end).unwrap_or_default();
        if opening && !ALLOWED_ENVIRONMENTS.contains(&name) {
            return Err(format!("{name} is not an Anki math environment"));
        }
        if opening {
            open.push(name);
            rest = tail.get(end..).unwrap_or_default();
            continue;
        }
        if open.pop() != Some(name) {
            return Err(format!("{name} does not close a math environment"));
        }
        rest = tail.get(end..).unwrap_or_default();
    }
    if open.is_empty() {
        Ok(())
    } else {
        Err(String::from("math leaves an environment open"))
    }
}

fn next_environment(source: &str) -> Option<(usize, bool)> {
    let first_begin = source.find("\\begin{").map(|index| (index, true));
    let first_end = source.find("\\end{").map(|index| (index, false));
    match (first_begin, first_end) {
        (Some(left), Some(right)) => {
            Some(if left.0 <= right.0 { left } else { right })
        }
        (found, None) | (None, found) => found,
    }
}

#[cfg(test)]
mod tests {
    use super::check_mathjax;

    const REJECTED: &[(&str, &str)] = &[
        (r"$x$", "$"),
        (r"\require{color}", "require"),
        (r"\usepackage{amsmath}", "usepackage"),
        (r"\documentclass{article}", "documentclass"),
        (r"\label{eq:1}", "label"),
        (r"\ref{eq:1}", "ref"),
        (r"\eqref{eq:1}", "eqref"),
        (r"\tag{1}", "tag"),
        (r"\SI{3}{\metre}", "SI"),
        (r"\num{3}", "num"),
        (r"\textbf{bold}", "textbf"),
        (r"\textit{ital}", "textit"),
        (r"\emph{em}", "emph"),
        (r"\section{One}", "section"),
        (r"\bibliography{refs}", "bibliography"),
        (r"\cite{key}", "cite"),
        (r"\includegraphics{x.png}", "includegraphics"),
        (r"\begin{tikzpicture}\end{tikzpicture}", "tikzpicture"),
        (r"\begin{document}x\end{document}", "document"),
        (r"\input{x}", "input"),
        (r"\def\a{1}", "def"),
        (r"\newcommand{\a}{1}", "newcommand"),
        (r"\ce{H2O}", "ce"),
        (r"\newline", "newline"),
        ("x\ny", "newline"),
        (r"\(x\)", "delimiter"),
        (r"\begin{matrix} 1 & 2", "open"),
        (r"\end{matrix}", "close"),
    ];

    #[test]
    fn package_dependent_latex_is_rejected() {
        for (latex, expected) in REJECTED {
            let message = check_mathjax(latex).expect_err(latex);
            assert!(
                message.contains(expected)
                    || message.contains("line")
                    || message.contains("environment")
                    || message.contains("delimiter"),
                "{latex}: {message}"
            );
        }
    }
}
