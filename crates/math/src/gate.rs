//! Anki `MathJax` compatibility gate for generated LaTeX.
//!
//! Anki ships `MathJax` 3.2 with the `mathtools` and `noerrors` packages, and
//! removes `textmacros`. It renders `\(...\)` inline and `\[...\]` display, and
//! does not enable `$` delimiters. Anything outside that subset is rejected
//! before it can reach the collection.

use crate::{ALLOWED_ENVIRONMENTS, REJECTED_COMMANDS};

/// Rejects LaTeX that Anki cannot render inside a note field.
pub fn check_mathjax(latex: &str) -> Result<(), String> {
    if latex.contains('$') {
        return Err(String::from(
            "math uses `$`; Anki only renders `\\(...\\)` and `\\[...\\]`",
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
    if latex.contains('#') {
        return Err(String::from("math contains Typst code"));
    }
    check_environments(latex)?;
    check_commands(latex)
}

fn check_commands(latex: &str) -> Result<(), String> {
    for command in commands(latex) {
        if REJECTED_COMMANDS.contains(&command.as_str()) {
            return Err(format!("`\\{command}` is not available in Anki math"));
        }
    }
    Ok(())
}

/// Every control word in a span, without its leading backslash.
fn commands(latex: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = latex;
    while let Some(index) = rest.find('\\') {
        let after = rest.get(index.saturating_add(1)..).unwrap_or("");
        let name: String = after
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        if !name.is_empty() {
            found.push(name);
        }
        rest = after;
    }
    found
}

fn check_environments(latex: &str) -> Result<(), String> {
    let mut open: Vec<&str> = Vec::new();
    for name in environment_names(latex, "\\begin{")? {
        if !ALLOWED_ENVIRONMENTS.contains(&name) {
            return Err(format!("`{name}` is not an Anki math environment"));
        }
        open.push(name);
    }
    for name in environment_names(latex, "\\end{")? {
        if open.pop() != Some(name) {
            return Err(format!("`{name}` does not close a math environment"));
        }
    }
    if open.is_empty() {
        Ok(())
    } else {
        Err(String::from("math leaves an environment open"))
    }
}

fn environment_names<'a>(
    latex: &'a str,
    marker: &str,
) -> Result<Vec<&'a str>, String> {
    let mut names = Vec::new();
    let mut rest = latex;
    while let Some(index) = rest.find(marker) {
        let tail = rest
            .get(index.saturating_add(marker.len())..)
            .unwrap_or_default();
        let Some(end) = tail.find('}') else {
            return Err(String::from("math has an unterminated environment"));
        };
        names.push(tail.get(..end).unwrap_or_default());
        rest = tail.get(end..).unwrap_or_default();
    }
    Ok(names)
}
