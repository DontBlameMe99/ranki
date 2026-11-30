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
    if latex.contains('#') {
        return Err(String::from("math contains Typst code"));
    }
    check_environments(latex)?;
    check_commands(latex)
}

fn check_commands(latex: &str) -> Result<(), String> {
    for command in commands(latex) {
        if REJECTED_COMMANDS.contains(&command.as_str()) {
            return Err(format!("\\{command} is not available in Anki math"));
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
            return Err(format!("{name} is not an Anki math environment"));
        }
        open.push(name);
    }
    for name in environment_names(latex, "\\end{")? {
        if open.pop() != Some(name) {
            return Err(format!("{name} does not close a math environment"));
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

#[cfg(test)]
mod tests {
    use super::check_mathjax;

    /// LaTeX Anki renders with its default `MathJax` packages.
    const ACCEPTED: &[&str] = &[
        r"x^2",
        r"\frac{a}{b}",
        r"\sqrt[n]{x}",
        r"\sum_{i=1}^{n} i",
        r"\int_0^1 f(x)\,\mathrm{d}x",
        r"\alpha \leq \beta \to \infty",
        r"\mathbb{R} \subseteq \mathbb{C}",
        r"\left(\frac{a}{b}\right)",
        r"\begin{matrix} 1 & 2 \\ 3 & 4 \end{matrix}",
        r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
        r"\begin{cases} 1 & x > 0 \\ 0 & \text{else} \end{cases}",
        r"\text{if } x > 0",
        r"\operatorname{sgn}(x)",
        r"\color{red}{x}",
        r"\cancel{x}",
        r"\boxed{x}",
        r"\overline{x} \underbrace{y}",
        r"\binom{n}{k}",
        r"\lVert x \rVert",
    ];

    /// LaTeX that needs a package Anki does not ship, or leaves the math block.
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
    fn anki_safe_latex_is_accepted() {
        for latex in ACCEPTED {
            assert_eq!(check_mathjax(latex), Ok(()), "{latex}");
        }
    }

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

    #[test]
    fn every_rejected_command_names_the_command() {
        for command in crate::REJECTED_COMMANDS {
            let latex = format!("\\{command}{{x}}");
            let message = check_mathjax(&latex).expect_err(&latex);
            assert!(message.contains(command), "{latex}: {message}");
        }
    }
}
