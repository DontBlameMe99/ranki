use super::{question_seed, start_review};
use crate::card_view::Rendered;

type Span = (&'static str, bool);

const STUDIED: &[Span] = &[
    (r"\frac{a + b}{c - d} \leq \alpha^{2}", false),
    (
        r"\sum_{i = 1}^{n} \frac{1}{i^{2}} = \frac{\pi^{2}}{6}",
        true,
    ),
    (r"\subseteq", false),
];

fn undrawn(body: &Rendered, spans: &[Span]) -> Vec<&'static str> {
    spans
        .iter()
        .filter(|(source, block)| !body.math_prepared(source, *block))
        .map(|(source, _)| *source)
        .collect()
}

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
