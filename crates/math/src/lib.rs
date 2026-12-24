#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
//! LaTeX is canonical in storage. Only math spans convert; the rest of a field passes
//! through byte for byte.

mod commands;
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
pub static NEW_COMPUTER_MODERN_MATH_OTF: &[u8] =
    include_bytes!("../fonts/NewCMMath-Regular.otf");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    pub field: usize,
    pub message: String,
}

impl fmt::Display for FieldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let field = self.field.saturating_add(1);
        write!(formatter, "field {field}: {}", self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedField {
    pub editor: String,
    pub stored: String,
}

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
    // MathJax 2 spellings Anki's MathJax 3 dropped. Ranki draws them; Typst mode never writes math Anki would show as undefined.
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

pub(crate) fn cloze_signature(text: &str) -> Vec<u32> {
    let mut numbers = Vec::new();
    for marker in ranki_model::cloze_markers(text) {
        numbers.extend(marker.numbers);
    }
    numbers
}

pub(crate) fn skip_spaces(latex: &str, cursor: usize) -> usize {
    let rest = latex.get(cursor..).unwrap_or_default();
    cursor.saturating_add(rest.len().saturating_sub(rest.trim_start().len()))
}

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
        // Typst has no \set escape, so a LaTeX set is read as the braces it draws.
        (r"$\set{1, 2}$", "\\(\\left\\{1 , 2\\right\\}\\)"),
        (
            r#"$mat(delim: "[", 1, 2)$"#,
            "\\(\\begin{bmatrix} 1 & 2 \\end{bmatrix}\\)",
        ),
        (
            "$mat(delim: none, 1, 2)$",
            "\\(\\begin{pmatrix} 1 & 2 \\end{pmatrix}\\)",
        ),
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
        (r"$x primes(3)$", "\\(x '''\\)"),
        (r#"$class("relation", x)y$"#, "\\(xy\\)"),
        (r"$serif(A)$", "\\(\\mathit{A}\\)"),
        (r"$serif(a + b)/c$", "\\(\\frac{\\mathit{a + b}}{c}\\)"),
        (r"$scr(A)$", "\\(\\mathcal{A}\\)"),
        (r"$\Set{x}$", "\\(\\left\\{x\\right\\}\\)"),
        ("$\"C#\"$", "\\(\\text{C\\#}\\)"),
        ("$\"a & b\"$", "\\(\\text{a \\& b}\\)"),
        (
            "$\"\\begin{matrix}\" & x$",
            "\\(\\begin{aligned} \\text{\\begin{matrix}} & x \\end{aligned}\\)",
        ),
        (r"$x\ y$", "\\(\\begin{aligned} x \\\\ y \\end{aligned}\\)"),
        ("$\"a b\"$", "\\(\\text{a b}\\)"),
        (
            "$mat(1, 0, 1; 0, 1, 2; augment: #2)$",
            "\\(\\begin{pmatrix}\\begin{array}{cc|c} 1 & 0 & 1 \\\\ 0 & 1 & 2 \\end{array}\\end{pmatrix}\\)",
        ),
        (
            r#"$mat(delim: "[", 1, 0, 1; 0, 1, 2; augment: #2)$"#,
            "\\(\\begin{bmatrix}\\begin{array}{cc|c} 1 & 0 & 1 \\\\ 0 & 1 & 2 \\end{array}\\end{bmatrix}\\)",
        ),
        (
            "$mat(1, 0; 0, 1; augment: none)$",
            "\\(\\begin{pmatrix} 1 & 0 \\\\ 0 & 1 \\end{pmatrix}\\)",
        ),
        (
            "$mat(1, 2; 3, 4; augment: #1) / 2$",
            "\\(\\frac{\\begin{pmatrix}\\begin{array}{c|c} 1 & 2 \\\\ 3 & 4 \\end{array}\\end{pmatrix}}{2}\\)",
        ),
        (
            "$2 / mat(1, 2; 3, 4; augment: #1)$",
            "\\(\\frac{2}{\\begin{pmatrix}\\begin{array}{c|c} 1 & 2 \\\\ 3 & 4 \\end{array}\\end{pmatrix}}\\)",
        ),
        (
            "$mat(delim: none, 1, 2; augment: #1)$",
            "\\(\\begin{pmatrix}\\begin{array}{c|c} 1 & 2 \\end{array}\\end{pmatrix}\\)",
        ),
        (
            "$mat(1, 2; 3, 4; augment: #1) = mat(5, 6; 7, 8)$",
            "\\(\\begin{pmatrix}\\begin{array}{c|c} 1 & 2 \\\\ 3 & 4 \\end{array}\\end{pmatrix} = \\begin{pmatrix} 5 & 6 \\\\ 7 & 8 \\end{pmatrix}\\)",
        ),
        (
            r#"$vec("a:b", c)$"#,
            "\\(\\begin{pmatrix} \\text{a:b} \\\\ c \\end{pmatrix}\\)",
        ),
        (r#"$"RANKIAUGMENT0"$"#, "\\(\\text{RANKIAUGMENT0}\\)"),
        (
            r#"$"RANKIAUGMENT0" + mat(1, 2; augment: #1)$"#,
            "\\(\\text{RANKIAUGMENT0} + \\begin{pmatrix}\\begin{array}{c|c} 1 & 2 \\end{array}\\end{pmatrix}\\)",
        ),
        (
            "$mat(1, 2, augment: 1; 3, 4)$",
            "\\(\\begin{pmatrix}\\begin{array}{c|c} 1 & 2 \\\\ 3 & 4 \\end{array}\\end{pmatrix}\\)",
        ),
        (
            "$mat(1, 2, augment: none; 3, 4)$",
            "\\(\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\\)",
        ),
        (
            "$mat(1, 2; augment: none, 3, 4)$",
            "\\(\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\\)",
        ),
        (
            "$ mat(1, 2; 3, 4) & mat(5, 6; 7, 8) $",
            "\\[\\begin{aligned} \\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix} & \\begin{pmatrix} 5 & 6 \\\\ 7 & 8 \\end{pmatrix} \\end{aligned}\\]",
        ),
    ];

    const REJECTED: &[&str] = &[
        "$x^2",
        "cost $5",
        "$$",
        "$#let a = 1$",
        "$#for x in (1, 2) [$x$]$",
        "$#import \"x.typ\"$",
        "$#include \"x.typ\"$",
        "$#if true [x]$",
        "$#2$",
        "$mat(1, 2; augment: #foo)$",
        "$vec(augment: #1, 1, 2)$",
        "$mat(1, 0; 0, 1; augment: #5)$",
        "$mat(delim: #2, 1, 2)$",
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
