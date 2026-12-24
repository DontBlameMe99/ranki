use rune::{Align, El, TextEdit, TextStyle, Tx};

use crate::{
    app::{State as AppState, UiAction, dispatch},
    card_view,
};

use super::Phase;

pub(super) fn input(state: &AppState, width: f32) -> El {
    let colors = state.colors();
    let kit = state.kit();
    let editor =
        rune::text_input(&state.review.typed, TextStyle::new(20.0, 400.0))
            .single_line()
            .focusable(true)
            .key("review-typeans-input")
            .label("Your answer")
            .align(Align::Center)
            .color(colors.text)
            .placeholder("Type the answer", colors.overlay)
            .caret(colors.mauve, kit.selection())
            .on_edit(|app: &mut AppState| &mut app.review.typed)
            .on_submit(|app: &mut AppState, tx: &mut Tx| {
                dispatch(app, &UiAction::Reveal, tx);
            });
    card_view::typing_box(state, width, editor)
}

pub(super) fn reset(state: &mut AppState) {
    state.review.typed = TextEdit::new("");
    focus(state, state.review.phase == Phase::Question);
}

pub(super) fn focus(state: &mut AppState, focused: bool) {
    let typing = state
        .review
        .question
        .as_ref()
        .is_some_and(|side| side.typing.is_some());
    state.review.typed.focused = focused && typing;
}
