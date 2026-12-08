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
mod tylax_idents;
mod typst;

use std::fmt;

use ranki_model::MathSyntax;

pub use compat::for_renderer;
pub use gate::check_mathjax;
pub use glyphs::macro_glyphs;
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

#[cfg(test)]
mod tests {
    use ranki_model::MathSyntax;

    use super::{
        FieldError, LoadedField, NEW_COMPUTER_MODERN_MATH_OTF, to_editor,
        to_storage,
    };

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
    fn accepted_typst_becomes_anki_latex() {
        for (input, expected) in ACCEPTED {
            assert_eq!(storage(input).as_deref(), Ok(*expected), "{input}");
        }
    }

    #[test]
    fn rejected_typst_blocks_the_save() {
        for input in REJECTED {
            assert!(storage(input).is_err(), "{input} must be rejected");
        }
    }

    /// Accepted inputs the in-app renderer draws as source text.
    ///
    /// `latex-rust` rejects `#` inside `\\text`, which `MathJax` renders, so the
    /// app falls back to source while Anki shows the character.
    const RENDER_FALLBACK: &[&str] = &["$\"\\begin{matrix}\" & x$"];

    #[test]
    fn generated_latex_renders_in_the_in_app_renderer() {
        for (input, _) in ACCEPTED {
            check_render(input);
        }
    }

    #[test]
    fn the_shipped_font_draws_the_whole_symbol_catalog() {
        let font =
            latex_rust::MathFont::from_bytes(NEW_COMPUTER_MODERN_MATH_OTF)
                .expect("math font");
        // A container row names the character the command is known by, not one
        // the layout draws: `\sqrt` is laid out as a radical.
        let drawn = |entry: &latex_rust::SymbolEntry| {
            entry.kind == latex_rust::SymbolKind::Container
                || entry.glyph.chars().all(|symbol| font.glyph(symbol).is_ok())
        };
        for entry in latex_rust::symbols() {
            assert!(
                drawn(entry),
                "{} has no glyph in the shipped font",
                entry.command_name()
            );
        }
    }

    fn check_render(input: &str) {
        let converted = storage(input).expect("converted");
        assert!(!anki_spans(&converted).is_empty(), "{input}: no math");
        if !RENDER_FALLBACK.contains(&input) {
            render_all(input, &converted);
        }
    }

    fn render_all(input: &str, converted: &str) {
        let font =
            latex_rust::MathFont::from_bytes(NEW_COMPUTER_MODERN_MATH_OTF)
                .expect("math font");
        let em = latex_rust::Dim::parse("12.0");
        for (body, style) in anki_spans(converted) {
            let ast = latex_rust::parse(body)
                .unwrap_or_else(|error| panic!("{input}: {error}"));
            latex_rust::layout_with_em_size_pt(&ast, &font, style, &em)
                .unwrap_or_else(|error| panic!("{input}: {error}"));
        }
    }

    /// Every Anki math span in converted field text with its display style.
    fn anki_spans(text: &str) -> Vec<(&str, latex_rust::MathStyle)> {
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        while let Some(found) = next_span_at(text, cursor) {
            spans.push((found.body, found.style));
            cursor = found.next;
        }
        spans
    }

    struct Opening {
        at: usize,
        open: &'static str,
        close: &'static str,
        style: latex_rust::MathStyle,
    }

    struct FoundSpan<'a> {
        body: &'a str,
        style: latex_rust::MathStyle,
        next: usize,
    }

    fn next_span_at(text: &str, cursor: usize) -> Option<FoundSpan<'_>> {
        let rest = text.get(cursor..)?;
        let opening = next_span(rest)?;
        let start = cursor
            .saturating_add(opening.at)
            .saturating_add(opening.open.len());
        let tail = text.get(start..)?;
        let end = tail.find(opening.close)?;
        Some(FoundSpan {
            body: tail.get(..end)?,
            style: opening.style,
            next: start
                .saturating_add(end)
                .saturating_add(opening.close.len()),
        })
    }

    fn next_span(rest: &str) -> Option<Opening> {
        let inline = rest.find("\\(");
        let display = rest.find("\\[");
        let at = match (inline, display) {
            (Some(left), Some(right)) => left.min(right),
            (Some(at), None) | (None, Some(at)) => at,
            (None, None) => return None,
        };
        let resolved = rest.get(at..).unwrap_or_default();
        Some(if resolved.starts_with("\\(") {
            Opening {
                at,
                open: "\\(",
                close: "\\)",
                style: latex_rust::MathStyle::Text,
            }
        } else {
            Opening {
                at,
                open: "\\[",
                close: "\\]",
                style: latex_rust::MathStyle::Display,
            }
        })
    }

    #[test]
    fn html_cloze_markers_and_media_pass_through() {
        let field = "<b>{{c1::capital}} $x^2$</b> <img src=\"pic.png\">";
        let converted = storage(field).expect("converted");
        assert_eq!(
            converted,
            "<b>{{c1::capital}} \\(x^2\\)</b> <img src=\"pic.png\">"
        );
        assert_eq!(
            ranki_model::cloze_ordinals(&[converted]),
            ranki_model::cloze_ordinals(&[field.to_owned()])
        );
    }

    #[test]
    fn a_closing_brace_inside_math_does_not_end_a_cloze() {
        let field = "{{c1::value $sqrt(frac(1, 2))$ math}}";
        let converted = storage(field).expect("converted");
        assert_eq!(converted, "{{c1::value \\(\\sqrt{\\frac{1}{2}}\\) math}}");
        assert!(converted.contains("}}"), "{converted}");
        let markers = ranki_model::cloze_markers(&converted);
        assert_eq!(markers.len(), 1);
        assert_eq!(
            markers.first().map(|marker| marker.body),
            Some("value \\(\\sqrt{\\frac{1}{2}}\\) math")
        );
    }

    #[test]
    fn latex_mode_passes_every_field_through_untouched() {
        let fields = vec![
            String::from("plain"),
            String::from("$x^2$"),
            String::from("\\(x^2\\)"),
            String::from("{{c1::a $ b}}"),
        ];
        let converted =
            to_storage(MathSyntax::Latex, &fields, &[]).expect("latex");
        assert_eq!(converted, fields);
    }

    #[test]
    fn unchanged_fields_keep_their_stored_latex() {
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
        assert_eq!(to_storage(MathSyntax::Typst, &edited, &loaded), Ok(stored));
    }

    #[test]
    fn edited_fields_are_converted_and_normalized() {
        let stored = vec![String::from("\\(\\frac{a}{b}\\)")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            loaded.first().map(|field| field.editor.as_str()),
            Some("$a/b$")
        );
        let edited = vec![String::from("$a/b$ plus $c$")];
        assert_eq!(
            to_storage(MathSyntax::Typst, &edited, &loaded).expect("converted"),
            vec![String::from("\\(\\frac{a}{b}\\) plus \\(c\\)")]
        );
    }

    #[test]
    fn stored_latex_that_cannot_be_typst_falls_back_to_latex() {
        // A box is Typst code, and the editor text may not hold code.
        let stored = vec![String::from("\\(\\boxed{x + y}\\)")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            loaded.first().map(|field| field.editor.as_str()),
            Some("\\(\\boxed{x + y}\\)")
        );
        assert_eq!(
            to_storage(MathSyntax::Typst, &stored, &loaded),
            Ok(stored.clone())
        );
    }

    #[test]
    fn display_latex_round_trips_as_display_typst() {
        let stored = vec![String::from("\\[\\sum_{i = 1}^n i\\]")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            loaded.first().map(|field| field.editor.as_str()),
            Some("$ sum_(i = 1)^n i $")
        );
        assert_eq!(to_storage(MathSyntax::Typst, &stored, &loaded), Ok(stored));
    }

    #[test]
    fn a_bare_matrix_opens_as_the_matrix_typst_draws() {
        let stored = vec![String::from(
            "\\(\\begin{matrix} 1 & 2 \\\\ 3 & 4 \\end{matrix}\\)",
        )];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            loaded.first().map(|field| field.editor.as_str()),
            Some("$mat(1, 2 ; 3, 4)$")
        );
        let edited = vec![String::from("$mat(1, 2 ; 3, 4)$ plus $c$")];
        assert_eq!(
            to_storage(MathSyntax::Typst, &edited, &loaded).expect("converted"),
            vec![String::from(
                "\\(\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\\) plus \\(c\\)"
            )]
        );
    }

    #[test]
    fn a_stored_matrix_keeps_the_brackets_it_has() {
        let cases = [
            (
                "\\((\\begin{matrix} 1 & 2 \\end{matrix})\\)",
                "$(mat(delim: none, 1, 2))$",
                "\\(\\left(\\begin{matrix} 1 & 2 \\end{matrix}\\right)\\)",
            ),
            (
                "\\(\\frac{\\begin{matrix} a \\end{matrix}}{b}\\)",
                "$frac(mat(a), b)$",
                "\\(\\frac{\\begin{pmatrix} a \\end{pmatrix}}{b}\\)",
            ),
        ];
        for (stored, editor, saved) in cases {
            let loaded = to_editor(MathSyntax::Typst, &[String::from(stored)]);
            assert_eq!(
                loaded.first().map(|field| field.editor.as_str()),
                Some(editor),
                "{stored}"
            );
            let edited = vec![format!("{editor} plus $c$")];
            assert_eq!(
                to_storage(MathSyntax::Typst, &edited, &loaded)
                    .expect("converted"),
                vec![format!("{saved} plus \\(c\\)")],
                "{stored}"
            );
        }
    }

    #[test]
    fn cloze_braces_inside_math_are_rejected() {
        let message = storage("{{c1::$\"}}\"$}}").expect_err("rejected");
        assert!(message.contains("cloze braces"), "{message}");
    }

    #[test]
    fn aligned_math_gets_an_environment_to_align_in() {
        let converted = storage("$ x &= y \\ y &= z $").expect("converted");
        assert!(converted.contains("\\begin{aligned}"), "{converted}");
        assert!(converted.contains("& = y \\\\"), "{converted}");
    }

    #[test]
    fn cloze_wrapped_math_round_trips() {
        let stored = vec![String::from("{{c1::\\(x\\)}}")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            loaded.first().map(|field| field.editor.as_str()),
            Some("{{c1::$x$}}")
        );
        assert_eq!(to_storage(MathSyntax::Typst, &stored, &loaded), Ok(stored));
    }

    #[test]
    fn one_character_scripts_lose_their_brackets() {
        let stored = vec![
            String::from("\\(x^{2}\\)"),
            String::from("\\[\\sum_{i = 1}^{n} i\\]"),
            String::from("\\(x^{n + 1}\\)"),
        ];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        let editors: Vec<&str> =
            loaded.iter().map(|field| field.editor.as_str()).collect();
        assert_eq!(editors, ["$x^2$", "$ sum_(i = 1)^n i $", "$x^(n + 1)$"]);
    }

    #[test]
    fn html_tags_and_their_attributes_pass_through() {
        assert_eq!(
            storage(r#"<a title="$y$">see $x$</a>"#).as_deref(),
            Ok(r#"<a title="$y$">see \(x\)</a>"#)
        );
        assert_eq!(
            storage(r#"<img src="cost$5.png">"#).as_deref(),
            Ok(r#"<img src="cost$5.png">"#)
        );
        assert_eq!(
            storage("x < 5 and $y$").as_deref(),
            Ok("x < 5 and \\(y\\)")
        );
        assert_eq!(
            storage("<b>bold</b> $y$").as_deref(),
            Ok("<b>bold</b> \\(y\\)")
        );
        assert_eq!(
            storage("x<y and $a$>$b$").as_deref(),
            Ok("x<y and \\(a\\)>\\(b\\)")
        );
    }

    #[test]
    fn switching_mode_still_preserves_an_untouched_field() {
        let stored = vec![String::from("\\(x^2\\)")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            to_storage(MathSyntax::Latex, &stored, &loaded),
            Ok(stored.clone())
        );
    }

    #[test]
    fn a_dollar_in_prose_makes_typst_fall_back_to_latex() {
        let stored = vec![String::from("costs $5 and \\(x\\)")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        assert_eq!(
            loaded.first().map(|field| field.editor.as_str()),
            Some("costs $5 and \\(x\\)")
        );
        assert_eq!(to_storage(MathSyntax::Typst, &stored, &loaded), Ok(stored));
    }

    #[test]
    fn errors_name_the_field_that_failed() {
        let fields = vec![String::from("$x$"), String::from("$y")];
        let errors =
            to_storage(MathSyntax::Typst, &fields, &[]).expect_err("rejected");
        assert_eq!(
            errors,
            vec![FieldError {
                field: 1,
                message: String::from(
                    "unclosed math: add a closing $, or escape a literal dollar as \\$"
                ),
            }]
        );
    }

    #[test]
    fn a_partial_edit_only_converts_the_edited_field() {
        let stored = vec![String::from("\\(a\\)"), String::from("\\(b\\)")];
        let loaded = to_editor(MathSyntax::Typst, &stored);
        let edited = vec![String::from("$a$"), String::from("$c$")];
        assert_eq!(
            to_storage(MathSyntax::Typst, &edited, &loaded).expect("converted"),
            vec![String::from("\\(a\\)"), String::from("\\(c\\)")]
        );
        let _: Vec<LoadedField> = loaded;
    }
}
