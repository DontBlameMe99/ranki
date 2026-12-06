//! Study screen: top bar, card stage, controls, and the session summary.

use ranki_motion::animations as motion;
use ranki_motion::land_whole;
use rune::{Cx, El, ScrollSpec, TextStyle, col, el, row, text};

use crate::{
    app::State as AppState,
    card_view, components,
    theme::{self, Bordered, Rounding, Style},
};

use super::{Phase, State, progress::session_complete};
use crate::theme::Pad;
use crate::theme::Space;

mod bar;
mod controls;
mod summary;

pub(super) const NARROW_REVIEW_WIDTH: f32 = 400.0;
pub(super) const CARD_TEXT_SCALE: f32 = 0.96;
pub(super) const COMPACT_RATING_CELL_HEIGHT: f32 = theme::BUTTON_HEIGHT;

pub(super) fn compact_review(width: f32) -> bool {
    width < NARROW_REVIEW_WIDTH
}

pub(super) fn rating_control_height(width: f32) -> f32 {
    if compact_review(width) {
        2.0 * COMPACT_RATING_CELL_HEIGHT + theme::RATING_GAP.px()
    } else {
        theme::CONTROL_HEIGHT
    }
}

pub(super) fn balanced_progress_width(width: f32) -> f32 {
    theme::PROGRESS_WIDTH.min(width - 480.0).max(80.0)
}

/// The panel's padding shrinks on short stages so the card text gets the room.
fn stage_padding(stage_height: f32) -> Space {
    if stage_height < 200.0 {
        Space::BLOCK
    } else {
        theme::STAGE_PADDING
    }
}

fn stage_content_height(stage_height: f32) -> f32 {
    (stage_height - stage_padding(stage_height).times(2).px() - 56.0).max(0.0)
}

/// The stage yields to short viewports; the scroll area holds the overflow.
///
/// Roomier windows keep the extra breathing room the desktop layout had
/// before; short ones spend it on the card instead of the empty margins.
fn fitted_stage_height(viewport_height: f32, width: f32) -> f32 {
    let reserve = if viewport_height >= 700.0 {
        48.0 + 18.0 + Space::GUTTER.px()
    } else {
        Space::GUTTER.px() + Space::SECTION.px()
    };
    (viewport_height
        - theme::TOPBAR_HEIGHT
        - theme::FOOTER_HEIGHT
        - rating_control_height(width)
        - reserve)
        .clamp(0.0, theme::STAGE_HEIGHT)
}

fn reading_label(state: &AppState) -> Option<String> {
    let note = state.review.note.as_ref()?;
    let model = state
        .models
        .iter()
        .find(|model| model.id == note.model_id)?;
    let index = model.fields.iter().position(|field| {
        field.eq_ignore_ascii_case("reading")
            || field.eq_ignore_ascii_case("kana")
            || field.eq_ignore_ascii_case("pronunciation")
    })?;
    let text = note.fields.get(index)?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The card body on the stage, kept across the commits that only change the
/// rest of the screen.
///
/// A stage commit would otherwise re-split the body into lines and rebuild
/// every line and image element, on the phone too, for a card that did not
/// change. The version covers everything the body draws from.
#[expect(
    clippy::too_many_arguments,
    reason = "a stage body needs the card, its size, the room, and the frame"
)]
fn stage_body(
    state: &AppState,
    card_id: u64,
    rendered: &card_view::Rendered,
    size: f32,
    stage_height: f32,
    reveal: bool,
    cx: &mut Cx<AppState>,
    id: &'static str,
) -> El {
    let version = (
        card_id,
        rendered.text.as_str(),
        rendered.media.len(),
        rendered.masks.len(),
        size.to_bits(),
        stage_height.to_bits(),
        reveal,
        state.width.to_bits(),
        state.theme(),
    );
    rune::memo(id, version, || {
        let sized = rendered.clone().with_size(size);
        card_view::view(state, &sized, stage_height, reveal, cx)
    })
}

pub(super) fn deck_name(state: &AppState) -> String {
    if state.review.scope_all {
        return String::from("All decks");
    }
    state
        .selected
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map_or_else(
            || String::from("All decks"),
            |deck| components::deck_label(&deck.name),
        )
}

pub(super) fn overline(label: &str, color: rune::Color) -> El {
    text(label).font(theme::TEXT_OVERLINE).color(color)
}

pub(super) fn separator(colors: theme::Palette) -> El {
    row()
        .w_full()
        .items_center()
        .gap_by(Space::RELATED)
        .child(el().h(1.0).grow(1.0).fill(colors.surface1))
        .child(overline("ANSWER", colors.subtext))
        .child(el().h(1.0).grow(1.0).fill(colors.surface1))
}

impl State {
    #[expect(
        clippy::excessive_nesting,
        clippy::too_many_lines,
        clippy::unused_self,
        reason = "the screen view owns one stage layout sequence"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let style = Style::new(colors, state.theme());
        let review = &state.review;
        let parent_width = state.width;
        let card_width = theme::stage_width(parent_width);
        let text_width =
            (card_width - 2.0 * theme::STAGE_PADDING.px()).max(0.0);
        let viewport_height = cx
            .layout("root")
            .and_then(|rect| rect.get(3).copied())
            .unwrap_or(800.0);
        let stage_height = fitted_stage_height(viewport_height, parent_width);
        let animations = state.animations();
        let swap = motion().stage;

        let body = if review.current.is_none()
            && review.answered == 0
            && review.load_error.is_some()
        {
            summary::load_failure_view(
                state,
                review.load_error.as_deref().unwrap_or(""),
            )
        } else if session_complete(state) {
            summary::summary_view(state, style, card_width)
        } else if review.current.is_none() {
            summary::caught_up_view(state, style, card_width)
        } else {
            let (question_size, answer_size) = card_view::stage_text_sizes(
                review.question.as_ref(),
                review.answer.as_ref(),
                stage_height,
                card_width,
                review.phase == Phase::Answer,
            );
            let reveal = review.phase == Phase::Answer;
            let occlusion = super::occlusion_card(state);
            let card_id = review
                .current
                .as_ref()
                .map_or(0, |card| u64::try_from(card.id).unwrap_or(0));
            // An occlusion card keeps one picture on the stage: the answer
            // body draws it, with the masks revealed.
            let question = review
                .question
                .as_ref()
                .filter(|_| !(reveal && occlusion))
                .map(|rendered| {
                    let body = stage_body(
                        state,
                        card_id,
                        rendered,
                        (question_size * CARD_TEXT_SCALE)
                            .max(card_view::MIN_STAGE_TEXT_SIZE),
                        stage_height,
                        reveal,
                        cx,
                        "review-question-body",
                    );
                    col().max_w(text_width).color(colors.text).child(body)
                });
            let reading = (review.phase == Phase::Answer)
                .then(|| reading_label(state))
                .flatten();
            let typing = review
                .question
                .as_ref()
                .filter(|_| review.phase == Phase::Question)
                .and_then(|side| side.typing.as_ref());
            let mut content =
                col()
                    .key("review-stage-content")
                    .w_full()
                    .min_h(stage_content_height(stage_height))
                    .items_center()
                    .justify_center()
                    .gap_by(Space::BLOCK)
                    .pad_b(Space::BLOCK)
                    .children((review.phase == Phase::Question).then(|| {
                        overline("RECALL THE MEANING", colors.subtext)
                    }))
                    .children(question)
                    .children(
                        typing.map(|_| super::typing::input(state, text_width)),
                    )
                    .children(reading.map(|label| {
                        text(label)
                            .font(TextStyle::new(18.0, 400.0))
                            .color(colors.subtext)
                    }));
            if review.phase == Phase::Answer {
                let answer_typing = review
                    .answer
                    .as_ref()
                    .and_then(|side| side.typing.as_ref());
                let answer = review.answer.as_ref().map(|rendered| {
                    let body = stage_body(
                        state,
                        card_id,
                        rendered,
                        (answer_size.unwrap_or(32.0) * CARD_TEXT_SCALE)
                            .max(card_view::MIN_STAGE_TEXT_SIZE),
                        stage_height,
                        reveal,
                        cx,
                        "review-answer-body",
                    );
                    col()
                        .max_w(text_width)
                        .items_center()
                        .gap_by(Space::GROUP)
                        .color(colors.mauve)
                        .child(body)
                        .children(answer_typing.map(|prompt| {
                            card_view::typing_comparison(
                                state,
                                prompt,
                                &review.typed.text,
                                text_width,
                            )
                        }))
                });
                // An occlusion card's picture and its revealed masks land with
                // the panel. Every other answer fades in instead: the stage
                // lands what changes inside it, so the answer opts back in.
                let mut answer_group = col().key("review-answer");
                if !occlusion {
                    answer_group = answer_group
                        .animated_changes()
                        .transition(swap.effect_at(animations))
                        .transition_motion(
                            swap.enter_at(animations),
                            swap.exit_at(animations),
                        )
                        .enter_in_instant();
                }
                let answer_body = col()
                    .key(format!(
                        "review-answer-{card_id}-{}",
                        review.animation_seq
                    ))
                    .w_full()
                    .items_center()
                    .gap_by(Space::SECTION)
                    .child(separator(colors))
                    .children(answer);
                content = content.child(
                    answer_group.w_full().items_center().child(answer_body),
                );
            }
            let shifted_content = content;
            let mut kit = state.kit();
            kit.c.border_base = colors.surface1;
            let viewport = col()
                .key("review-stage-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(shifted_content);
            let scroll = rune_kit::scroll_bar(
                &kit,
                "review-stage-scroll-area",
                "review-stage-scroll",
                viewport,
            )
            .w_full()
            .grow(1.0)
            .min_h(0.0);
            // The next card takes the last one's place whole. Its key carries
            // the card and the sequence, so a grade, a suspend, or an undo
            // mounts a new panel, and a panel fading in over the one leaving
            // draws two cards at once.
            let panel = land_whole(
                col()
                    .key(format!(
                        "review-stage-{card_id}-{}",
                        review.animation_seq
                    ))
                    .w(card_width)
                    .h(stage_height)
                    .pad(stage_padding(stage_height))
                    .rounded(Rounding::Stage)
                    .clipped(Rounding::Stage)
                    .fill(colors.surface0)
                    .child(scroll),
            );
            land_whole(
                col()
                    .grow(1.0)
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap_by(Space::SECTION)
                    .child(panel)
                    .child(if review.phase == Phase::Question {
                        controls::reveal_button(state, card_width)
                    } else {
                        controls::rating_row(state, style, card_width)
                    }),
            )
        };

        col()
            .w_full()
            .h_full()
            .fill(colors.base)
            .child(bar::topbar(state, parent_width))
            .child(body.pad_t(Space::GUTTER))
            .child(controls::footer(state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Space;

    #[test]
    fn short_viewports_fit_the_review_column() {
        for (width, height) in [(320.0, 480.0), (844.0, 390.0), (320.0, 568.0)]
        {
            let stage = fitted_stage_height(height, width);
            let used = theme::TOPBAR_HEIGHT
                + theme::FOOTER_HEIGHT
                + Space::GUTTER.px()
                + Space::SECTION.px()
                + rating_control_height(width)
                + stage;
            assert!(stage > 0.0, "{width}x{height} leaves no stage");
            assert!(used <= height, "{width}x{height} uses {used}pt");
        }
    }

    #[test]
    fn desktop_stage_height_is_unchanged() {
        assert_eq!(fitted_stage_height(800.0, 1280.0), 490.0);
    }
}
