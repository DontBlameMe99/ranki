//! Typst math input for note fields, converted to and from storage LaTeX.
//!
//! LaTeX is canonical in storage. A note always holds Anki `MathJax` spans
//! (`\(...\)` inline, `\[...\]` display). Typst mode only changes how field
//! text is read on the way in and how stored math is shown while editing.
//!
//! Only math spans are converted. HTML, cloze markers, media references, and
//! prose pass through byte for byte.

mod compat;
mod gate;
mod glyphs;
mod latex;
mod matrix;
mod scan;
mod tylax_idents;
mod typst;

use std::fmt;

use ranki_model::MathSyntax;

pub use compat::for_renderer;
pub use gate::check_mathjax;
pub use glyphs::mathjax_glyph;
/// New Computer Modern Math, the face Typst draws math with: the Computer
/// Modern design LaTeX uses, extended to the whole symbol catalog.
///
/// The card view typesets every math span with these bytes, and the tests here
/// lay the converted LaTeX out with the same face, so a command the shipped
/// font cannot draw fails here instead of reaching a card.
///
/// GUST Font License 1.0, an instance of the LaTeX Project Public License. The
/// license ships next to the font as `fonts/NewComputerModern-LICENSE.txt`.
pub static NEW_COMPUTER_MODERN_MATH_OTF: &[u8] =
    include_bytes!("../fonts/NewCMMath-Regular.otf");

/// A field that could not be converted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    /// Zero-based index of the field in the note.
    pub field: usize,
    /// Why the field was rejected.
    pub message: String,
}

impl fmt::Display for FieldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let field = self.field.saturating_add(1);
        write!(formatter, "field {field}: {}", self.message)
    }
}

/// A stored field paired with the text the editor showed for it.
///
/// Saving an untouched field writes `stored` back unchanged, so a note only
/// normalizes when the author actually edits it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedField {
    /// Text shown in the editor.
    pub editor: String,
    /// Field text exactly as stored in the collection.
    pub stored: String,
}

/// Converts editor field text into the LaTeX that is stored in Anki.
///
/// `loaded` comes from [`to_editor`] for the same fields. A field whose editor
/// text is unchanged keeps its stored LaTeX.
///
/// # Errors
/// Returns one [`FieldError`] per field that cannot be converted safely.
pub fn to_storage(
    syntax: MathSyntax,
    fields: &[String],
    loaded: &[LoadedField],
) -> Result<Vec<String>, Vec<FieldError>> {
    let mut converted = Vec::with_capacity(fields.len());
    let mut errors = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        match convert_field(syntax, field, loaded.get(index)) {
            Ok(text) => converted.push(text),
            Err(message) => errors.push(FieldError {
                field: index,
                message,
            }),
        }
    }
    if errors.is_empty() {
        Ok(converted)
    } else {
        Err(errors)
    }
}

fn convert_field(
    syntax: MathSyntax,
    field: &str,
    loaded: Option<&LoadedField>,
) -> Result<String, String> {
    if let Some(known) = loaded
        && known.editor == field
    {
        return Ok(known.stored.clone());
    }
    if syntax == MathSyntax::Latex {
        return Ok(field.to_owned());
    }
    typst::to_storage(field)
}

/// Converts stored field text into the text an editor should show.
///
/// Fields that need no conversion, or whose LaTeX cannot be represented as
/// Typst, come back unchanged so the author can still edit the LaTeX.
#[must_use]
pub fn to_editor(syntax: MathSyntax, fields: &[String]) -> Vec<LoadedField> {
    fields
        .iter()
        .map(|field| {
            let editor = match syntax {
                MathSyntax::Latex => None,
                MathSyntax::Typst => latex::to_typst(field),
            };
            LoadedField {
                editor: editor.unwrap_or_else(|| field.clone()),
                stored: field.clone(),
            }
        })
        .collect()
}

/// The distinct LaTeX commands a converted span may not contain.
///
/// Every entry either needs a `MathJax` package Anki does not ship, or is a
/// command Anki's math mode does not draw.
pub(crate) const REJECTED_COMMANDS: &[&str] = &[
    "require",
    "usepackage",
    "documentclass",
    "label",
    "ref",
    "eqref",
    "tag",
    "SI",
    "num",
    "ang",
    "si",
    "input",
    "include",
    "def",
    "gdef",
    "edef",
    "xdef",
    "newcommand",
    "renewcommand",
    "providecommand",
    "textbf",
    "textit",
    "texttt",
    "textsf",
    "textrm",
    "emph",
    "section",
    "subsection",
    "subsubsection",
    "chapter",
    "paragraph",
    "bibliography",
    "bibliographystyle",
    "cite",
    "nocite",
    "includegraphics",
    "tikz",
    "ce",
    "pu",
    "newpage",
    "clearpage",
    "vspace",
    "newline",
    "linebreak",
    // MathJax 2 spellings Anki's MathJax 3 no longer defines. Ranki still draws
    // them, so an existing note keeps its picture, but Typst mode never writes
    // math that would show as undefined text in Anki.
    "dag",
    "ddag",
    "P",
    "copyright",
    "pounds",
    "cent",
    "mathellipsis",
    "raisebox",
    "medspace",
    "thickspace",
    "hfill",
];

/// LaTeX environments `MathJax` renders in a note field.
pub(crate) const ALLOWED_ENVIRONMENTS: &[&str] = &[
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "cases",
    "array",
    "aligned",
    "align",
    "alignat",
    "gather",
    "gathered",
    "split",
    "subarray",
    "substack",
    "eqnarray",
];

/// Cloze marker numbers in the order they appear, used to prove a conversion
/// did not move or renumber a card.
pub(crate) fn cloze_signature(text: &str) -> Vec<u32> {
    let mut numbers = Vec::new();
    for marker in ranki_model::cloze_markers(text) {
        numbers.extend(marker.numbers);
    }
    numbers
}

/// The first byte that is not whitespace, at or after `cursor`.
pub(crate) fn skip_spaces(latex: &str, cursor: usize) -> usize {
    let rest = latex.get(cursor..).unwrap_or_default();
    cursor.saturating_add(rest.len().saturating_sub(rest.trim_start().len()))
}

/// Byte index of the brace that closes the group whose opening brace precedes
/// `rest`.
pub(crate) fn brace_close(rest: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (index, character) in rest.char_indices() {
        depth = match character {
            '{' => depth.saturating_add(1),
            '}' => depth.checked_sub(1)?,
            _ => depth,
        };
        if depth == 0 {
            return Some(index);
        }
    }
    None
}

/// Whether a character continues a name, as the `c` in `frac(` does.
pub(crate) const fn is_name_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.')
}

#[cfg(test)]
mod tests {
    use ranki_model::MathSyntax;

    use super::{to_editor, to_storage};

    fn storage(field: &str) -> Result<String, String> {
        to_storage(MathSyntax::Typst, &[field.to_owned()], &[])
            .map(|fields| fields.into_iter().next().unwrap_or_default())
            .map_err(|errors| {
                errors
                    .into_iter()
                    .next()
                    .map_or_else(String::new, |error| error.message)
            })
    }

    /// Typst input and the LaTeX Anki must receive for it.
    const ACCEPTED: &[(&str, &str)] = &[
        ("$x^2$", "\\(x^2\\)"),
        ("$ x^2 $", "\\[x^2\\]"),
        ("$frac(a, b)$", "\\(\\frac{a}{b}\\)"),
        ("$ a/b $", "\\[\\frac{a}{b}\\]"),
        ("$sqrt(2)$", "\\(\\sqrt{2}\\)"),
        ("$sum_(i=1)^n i$", "\\(\\sum_{i = 1}^n i\\)"),
        ("$alpha + beta$", "\\(\\alpha + \\beta\\)"),
        (
            "$ mat(1, 2; 3, 4) $",
            "\\[\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\\]",
        ),
        (
            "$vec(1, 2)$",
            "\\(\\begin{pmatrix} 1 \\\\ 2 \\end{pmatrix}\\)",
        ),
        ("$ x \"and\" y $", "\\[x \\text{and} y\\]"),
        (
            "$ integral_0^1 f(x) dif x $",
            "\\[\\int_0^1 f\\left(x\\right) \\mathrm{d} x\\]",
        ),
        ("$upright(A)$", "\\(\\mathrm{A}\\)"),
        ("$arrow(v)$", "\\(\\overrightarrow{v}\\)"),
        (
            "answer: $x^2$ and $ y^2 $",
            "answer: \\(x^2\\) and \\[y^2\\]",
        ),
        // Typst has no `\set` escape, so the set a LaTeX note writes is read
        // as the braces it draws.
        (r"$\set{1, 2}$", "\\(\\left\\{1 , 2\\right\\}\\)"),
        // Typst draws `mat` in parentheses and a vector as one column.
        (
            r#"$mat(delim: "[", 1, 2)$"#,
            "\\(\\begin{bmatrix} 1 & 2 \\end{bmatrix}\\)",
        ),
        (
            "$mat(delim: none, 1, 2)$",
            "\\(\\begin{pmatrix} 1 & 2 \\end{pmatrix}\\)",
        ),
        // Brackets the author wrote around the matrix are the only ones.
        (
            "$(mat(delim: none, 1, 2))$",
            "\\(\\left(\\begin{matrix} 1 & 2 \\end{matrix}\\right)\\)",
        ),
        (
            r#"$vec(delim: "[", 1, 2)$"#,
            "\\(\\begin{bmatrix} 1 \\\\ 2 \\end{bmatrix}\\)",
        ),
        (r"$bracket.l x bracket.r$", "\\(\\left[x\\right]\\)"),
        (
            r"$vec(delim: bracket.l, 1, 2)$",
            "\\(\\begin{bmatrix} 1 \\\\ 2 \\end{bmatrix}\\)",
        ),
        // Calls `Tylax` writes as their own name, as their content, or as an
        // accent.
        (r"$x primes(3)$", "\\(x '''\\)"),
        (r#"$class("relation", x)y$"#, "\\(xy\\)"),
        (r"$serif(A)$", "\\(\\mathit{A}\\)"),
        (r"$serif(a + b)/c$", "\\(\\frac{\\mathit{a + b}}{c}\\)"),
        (r"$scr(A)$", "\\(\\mathcal{A}\\)"),
        (r"$\Set{x}$", "\\(\\left\\{x\\right\\}\\)"),
        // `#` and `&` are markup in TeX, so text keeps them escaped.
        ("$\"C#\"$", "\\(\\text{C\\#}\\)"),
        ("$\"a & b\"$", "\\(\\text{a \\& b}\\)"),
        (
            "$\"\\begin{matrix}\" & x$",
            "\\(\\begin{aligned} \\text{\\begin{matrix}} & x \\end{aligned}\\)",
        ),
        (r"$x\ y$", "\\(\\begin{aligned} x \\\\ y \\end{aligned}\\)"),
        ("$\"a b\"$", "\\(\\text{a b}\\)"),
        (
            "$ mat(1, 2; 3, 4) & mat(5, 6; 7, 8) $",
            "\\[\\begin{aligned} \\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix} & \\begin{pmatrix} 5 & 6 \\\\ 7 & 8 \\end{pmatrix} \\end{aligned}\\]",
        ),
    ];

    /// Typst input that must block the save.
    const REJECTED: &[&str] = &[
        "$x^2",
        "cost $5",
        "$$",
        "$#let a = 1$",
        "$#for x in (1, 2) [$x$]$",
        "$#import \"x.typ\"$",
        "$#include \"x.typ\"$",
        "$#if true [x]$",
        "$frac(1, 2",
        "a $ b $ c $",
        "{{c1::$\"}}\"$}}",
        "$\"}\"$",
    ];

    #[test]
    fn accepted_typst_becomes_anki_latex_and_rejected_blocks_the_save() {
        for (input, expected) in ACCEPTED {
            assert_eq!(storage(input).as_deref(), Ok(*expected), "{input}");
        }
        for input in REJECTED {
            assert!(storage(input).is_err(), "{input} must be rejected");
        }
        {
            // A closing brace inside math does not end a cloze.
            let field = "{{c1::value $sqrt(frac(1, 2))$ math}}";
            let converted = storage(field).expect("converted");
            assert_eq!(
                converted,
                "{{c1::value \\(\\sqrt{\\frac{1}{2}}\\) math}}"
            );
            assert!(converted.contains("}}"), "{converted}");
            let markers = ranki_model::cloze_markers(&converted);
            assert_eq!(markers.len(), 1);
            assert_eq!(
                markers.first().map(|marker| marker.body),
                Some("value \\(\\sqrt{\\frac{1}{2}}\\) math")
            );
        }
        {
            // Unchanged fields keep their stored latex.
            let stored = vec![String::from("\\(\\frac{a}{b}\\) and $x$")];
            let loaded = to_editor(MathSyntax::Typst, &stored);
            assert_eq!(
                loaded.first().map(|field| field.editor.as_str()),
                Some("\\(\\frac{a}{b}\\) and $x$")
            );
            let edited = vec![
                loaded
                    .first()
                    .map_or_else(String::new, |field| field.editor.clone()),
            ];
            assert_eq!(
                to_storage(MathSyntax::Typst, &edited, &loaded),
                Ok(stored)
            );
        }
    }
}
