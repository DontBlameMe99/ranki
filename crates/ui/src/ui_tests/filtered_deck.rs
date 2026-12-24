use super::{Fixture, STEP, click_key, no_save, seed};
use super::{question_seed, start_review};
use crate::card_view::Rendered;
use crate::filtered_deck;
use ranki_model::{FilteredDeck, FilteredOrder};
use rune::TextEdit;

fn dialog() -> Result<Fixture, String> {
    let mut f = seed(1, no_save())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        filtered_deck::open_create(state);
        state.filtered_deck.search = TextEdit::new("is:new");
    });
    f.rt.frame(STEP);
    Ok(f)
}

fn created_definition(f: &Fixture) -> Result<FilteredDeck, String> {
    let deck =
        f.rt.state
            .selected
            .ok_or("no deck selected after creating one")?;
    f.rt.state
        .store
        .filtered_deck(deck)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| String::from("the created deck is not filtered"))
}

#[test]
fn a_filled_second_search_sends_two_filters() -> Result<(), String> {
    let mut f = dialog()?;
    f.rt.update(|state, _| {
        state.filtered_deck.second_search = TextEdit::new("tag:hard");
        state.filtered_deck.second_limit = TextEdit::new("20");
        state.filtered_deck.order = FilteredOrder::Lapses;
    });
    f.rt.frame(STEP);

    click_key(&mut f.rt, "filtered-deck-create")?;
    let definition = created_definition(&f)?;
    assert_eq!(definition.terms.len(), 2, "the second filter was dropped");
    let second = definition.terms.get(1).ok_or("no second term")?;
    assert_eq!(second.search, "tag:hard");
    assert_eq!(second.limit, 20);
    assert_eq!(second.order, FilteredOrder::Lapses);
    assert!(
        !f.rt.state.filtered_deck.is_open(),
        "the dialog stayed open after creating"
    );
    Ok(())
}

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
