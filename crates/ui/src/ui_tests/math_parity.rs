//! Card math parity across the screens that draw a field.
//!
//! The math crate proves a `MathJax` span renders. These checks prove the study
//! screen actually draws it: every span in a card becomes a picture on both
//! sides, and a field reads as the characters `MathJax` draws instead of its
//! LaTeX.

use super::{question_seed, start_review};
use crate::card_view::Rendered;
use ranki_math::to_storage;
use ranki_model::MathSyntax;

/// One span in a card body: the source the view keeps and whether it displays.
type Span = (&'static str, bool);

/// The math a studied card draws.
const STUDIED: &[Span] = &[
    (r"\frac{a + b}{c - d} \leq \alpha^{2}", false),
    (
        r"\sum_{i = 1}^{n} \frac{1}{i^{2}} = \frac{\pi^{2}}{6}",
        true,
    ),
    (r"\subseteq", false),
];

/// The math a converted Typst field stores.
const CONVERTED: &[Span] = &[
    (r"\frac{a + b}{c - d} \leq \alpha^2", false),
    (r"\sum_{i = 1}^n \frac{1}{i^2}", false),
];

/// The spans a body did not draw.
fn undrawn(body: &Rendered, spans: &[Span]) -> Vec<&'static str> {
    spans
        .iter()
        .filter(|(source, block)| !body.math_prepared(source, *block))
        .map(|(source, _)| *source)
        .collect()
}

/// The question and answer bodies of one studied card.
fn studied(
    question: &str,
    answer: &str,
) -> Result<(Rendered, Rendered), String> {
    let mut fixture = question_seed(question, answer)?;
    start_review(&mut fixture);
    let state = &fixture.rt.state;
    let question = state.review.question.clone().ok_or("no question")?;
    let answer = state.review.answer.clone().ok_or("no answer")?;
    Ok((question, answer))
}

#[test]
fn a_studied_card_draws_its_math_on_both_sides() -> Result<(), String> {
    let question = format!(
        r"Solve \({}\) and \[{}\] <b>\({}\)</b>",
        STUDIED[0].0, STUDIED[1].0, STUDIED[2].0
    );
    let answer = format!(r"\[{}\] means \({}\)", STUDIED[1].0, STUDIED[0].0);
    let (front, back) = studied(&question, &answer)?;
    for (side, body, spans) in [
        ("question", &front, STUDIED),
        ("answer", &back, &STUDIED[..2]),
    ] {
        let missing = undrawn(body, spans);
        assert!(missing.is_empty(), "{side} does not draw {missing:?}");
        assert!(
            body.text.contains('π'),
            "{side} reads its math as LaTeX: {}",
            body.text
        );
        assert!(
            !body.text.contains(r"\leq"),
            "{side} keeps a raw command: {}",
            body.text
        );
    }
    Ok(())
}

#[test]
fn a_typst_field_draws_what_its_stored_latex_draws() -> Result<(), String> {
    let typst = format!(
        "Solve ${}$ and ${}$",
        r"frac(a + b, c - d) <= alpha^2", r"sum_(i=1)^n 1/i^2"
    );
    let stored = to_storage(MathSyntax::Typst, &[typst], &[])
        .map_err(|errors| format!("{errors:?}"))?;
    let field = stored.first().ok_or("the Typst field does not convert")?;
    // The card draws the converted field, and nothing else needs to move.
    let (question, _) = studied(field, "")?;
    let missing = undrawn(&question, CONVERTED);
    assert!(missing.is_empty(), "the card does not draw {missing:?}");
    assert!(question.text.contains('α'), "{}", question.text);
    Ok(())
}
