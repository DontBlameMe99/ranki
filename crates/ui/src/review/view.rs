use ranki_motion::animations as motion;
use ranki_motion::land_whole;
use rune::{Cx, El, ScrollSpec, TextStyle, col, el, row, text};

use crate::{
    app::{State as AppState, View},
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

fn stage_text_size(size: f32) -> f32 {
    let floor = if size >= card_view::MIN_READABLE_STAGE_TEXT_SIZE {
        card_view::MIN_READABLE_STAGE_TEXT_SIZE
    } else {
        card_view::MIN_STAGE_TEXT_SIZE
    };
    (size * CARD_TEXT_SCALE).max(floor)
}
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

pub fn toast_clearance(state: &AppState) -> f32 {
    if state.view != View::Review
        || state.review.current.is_none()
        || session_complete(state)
    {
        return theme::FOOTER_HEIGHT;
    }
    let controls = if state.review.phase == Phase::Question {
        theme::CONTROL_HEIGHT
    } else {
        rating_control_height(state.width)
    };
    let stage_height = fitted_stage_height(state.height, state.width);
    let available = (state.height
        - theme::TOPBAR_HEIGHT
        - Space::GUTTER.px()
        - theme::FOOTER_HEIGHT)
        .max(0.0);
    let content = stage_height + Space::SECTION.px() + controls;
    let centered_gap = (available - content).max(0.0) * 0.5;
    theme::FOOTER_HEIGHT + centered_gap + controls
}

pub(super) fn balanced_progress_width(width: f32) -> f32 {
    theme::PROGRESS_WIDTH.min(width - 480.0).max(80.0)
}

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

pub(super) fn answer_taller_than_stage(state: &AppState) -> bool {
    let stage_height = fitted_stage_height(state.height, state.width);
    let card_width = theme::stage_width(state.width);
    card_view::StageSizing::new(
        state.review.question.as_ref(),
        state.review.answer.as_ref(),
        stage_height,
    )
    .width(card_width)
    .answer_visible(true)
    .answer_taller_than_stage()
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

struct StageBody<'a> {
    state: &'a AppState,
    card_id: u64,
    rendered: &'a card_view::Rendered,
    size: f32,
    stage_height: f32,
    reveal: bool,
    id: &'static str,
}

impl StageBody<'_> {
    fn build(self) -> El {
        let state = self.state;
        let rendered = self.rendered;
        let version = (
            self.card_id,
            rendered.text.as_str(),
            rendered.media.len(),
            rendered.masks.len(),
            self.size.to_bits(),
            self.stage_height.to_bits(),
            self.reveal,
            state.width.to_bits(),
            state.theme(),
        );
        rune::memo(self.id, version, || {
            let sized = rendered.clone().with_size(self.size);
            card_view::StageView::new(state, &sized)
                .stage(self.stage_height, self.reveal)
                .build()
        })
    }
}

pub(super) fn deck_name(state: &AppState) -> String {
    if state.review.scope_all() {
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

#[derive(Clone, Copy)]
enum StageMode {
    Question,
    Answer { occlusion: bool },
}

impl StageMode {
    const fn is_answer(self) -> bool {
        matches!(self, Self::Answer { .. })
    }

    const fn is_occlusion(self) -> bool {
        matches!(self, Self::Answer { occlusion: true })
    }
}

struct StageMetrics {
    card_id: u64,
    question_size: f32,
    answer_size: Option<f32>,
    mode: StageMode,
}

struct ReviewScreen<'a> {
    state: &'a AppState,
    review: &'a super::State,
    style: Style,
    colors: theme::Palette,
    card_width: f32,
    text_width: f32,
    stage_height: f32,
    animations: bool,
}

impl<'a> ReviewScreen<'a> {
    fn new(state: &'a AppState, cx: &Cx<AppState>) -> Self {
        let style = Style::new(state.colors(), state.theme());
        let card_width = theme::stage_width(state.width);
        let text_width =
            (card_width - 2.0 * theme::STAGE_PADDING.px()).max(0.0);
        let viewport_height = cx
            .layout("root")
            .and_then(|rect| rect.get(3).copied())
            .unwrap_or(800.0);
        let stage_height = fitted_stage_height(viewport_height, state.width);
        Self {
            state,
            review: &state.review,
            style,
            colors: style.colors,
            card_width,
            text_width,
            stage_height,
            animations: state.animations(),
        }
    }

    fn render(&self) -> El {
        let state = self.state;
        col()
            .w_full()
            .h_full()
            .fill(self.colors.base)
            .child(bar::topbar(state, state.width))
            .child(self.body().pad_t(Space::GUTTER))
            .child(controls::footer(state))
    }

    fn body(&self) -> El {
        let state = self.state;
        let review = self.review;
        if review.current.is_none()
            && review.answered == 0
            && review.load_error.is_some()
        {
            summary::load_failure_view(
                state,
                review.load_error.as_deref().unwrap_or(""),
            )
        } else if session_complete(state) {
            summary::summary_view(state, self.style, self.card_width)
        } else if review.current.is_none() {
            summary::caught_up_view(state, self.style, self.card_width)
        } else {
            self.active_stage()
        }
    }

    fn metrics(&self) -> StageMetrics {
        let review = self.review;
        let (question_size, answer_size) = card_view::StageSizing::new(
            review.question.as_ref(),
            review.answer.as_ref(),
            self.stage_height,
        )
        .width(self.card_width)
        .answer_visible(review.phase == Phase::Answer)
        .sizes();
        let card_id = review
            .current
            .as_ref()
            .map_or(0, |card| u64::try_from(card.id).unwrap_or(0));
        let mode = if review.phase == Phase::Question {
            StageMode::Question
        } else {
            StageMode::Answer {
                occlusion: super::occlusion_card(self.state),
            }
        };
        StageMetrics {
            card_id,
            question_size,
            answer_size,
            mode,
        }
    }

    fn active_stage(&self) -> El {
        let metrics = self.metrics();
        let content = self.content(&metrics);
        let panel = self.stage_panel(&metrics, content);
        let controls = if self.review.phase == Phase::Question {
            controls::reveal_button(self.state, self.card_width)
        } else {
            controls::rating_row(self.state, self.style, self.card_width)
        };
        land_whole(
            col()
                .grow(1.0)
                .w_full()
                .items_center()
                .justify_center()
                .gap_by(Space::SECTION)
                .child(panel)
                .child(controls),
        )
    }

    fn content(&self, metrics: &StageMetrics) -> El {
        let review = self.review;
        let colors = self.colors;
        let reveal = metrics.mode.is_answer();
        let mut content = col()
            .key("review-stage-content")
            .w_full()
            .min_h(stage_content_height(self.stage_height))
            .items_center()
            .justify_center()
            .gap_by(Space::BLOCK)
            .pad_b(Space::BLOCK);
        if !reveal {
            content =
                content.child(overline("RECALL THE MEANING", colors.subtext));
        }
        if let Some(rendered) = review
            .question
            .as_ref()
            .filter(|_| !(reveal && metrics.mode.is_occlusion()))
        {
            content = content.child(self.question_el(metrics, rendered));
        }
        let typing = (!reveal)
            .then(|| {
                review
                    .question
                    .as_ref()
                    .and_then(|side| side.typing.as_ref())
            })
            .flatten();
        if typing.is_some() {
            content = content
                .child(super::typing::input(self.state, self.text_width));
        }
        let reading = reveal.then(|| reading_label(self.state)).flatten();
        if let Some(label) = reading {
            content = content.child(
                text(label)
                    .font(TextStyle::new(18.0, 400.0))
                    .color(colors.subtext),
            );
        }
        if reveal && let Some(answer) = self.answer_block(metrics) {
            content = content.child(answer);
        }
        content
    }

    fn question_el(
        &self,
        metrics: &StageMetrics,
        rendered: &card_view::Rendered,
    ) -> El {
        let body = StageBody {
            state: self.state,
            card_id: metrics.card_id,
            rendered,
            size: stage_text_size(metrics.question_size),
            stage_height: self.stage_height,
            reveal: metrics.mode.is_answer(),
            id: "review-question-body",
        }
        .build();
        col()
            .max_w(self.text_width)
            .color(self.colors.text)
            .child(body)
    }

    fn answer_el(
        &self,
        metrics: &StageMetrics,
        rendered: &card_view::Rendered,
    ) -> El {
        let body = StageBody {
            state: self.state,
            card_id: metrics.card_id,
            rendered,
            size: stage_text_size(metrics.answer_size.unwrap_or(32.0)),
            stage_height: self.stage_height,
            reveal: true,
            id: "review-answer-body",
        }
        .build();
        let mut answer = col()
            .max_w(self.text_width)
            .items_center()
            .gap_by(Space::GROUP)
            .color(self.colors.mauve)
            .child(body);
        let answer_typing = self
            .review
            .answer
            .as_ref()
            .and_then(|side| side.typing.as_ref());
        if let Some(prompt) = answer_typing {
            answer = answer.child(
                card_view::TypingComparison::new(
                    self.state,
                    prompt,
                    self.text_width,
                )
                .typed(&self.review.typed.text)
                .build(),
            );
        }
        answer
    }

    fn answer_block(&self, metrics: &StageMetrics) -> Option<El> {
        let review = self.review;
        let rendered = review.answer.as_ref()?;
        let answer = self.answer_el(metrics, rendered);
        let swap = motion().stage;
        let mut answer_group = col().key("review-answer");
        if !metrics.mode.is_occlusion() {
            answer_group = answer_group
                .transition(swap.effect_at(self.animations))
                .transition_motion(
                    swap.enter_at(self.animations),
                    swap.exit_at(self.animations),
                )
                .enter_in_instant();
        }
        if self.animations && !metrics.mode.is_occlusion() {
            answer_group = answer_group.animated_changes();
        }
        let answer_body = col()
            .key(format!(
                "review-answer-{}-{}",
                metrics.card_id, review.animation_seq
            ))
            .w_full()
            .items_center()
            .gap_by(Space::SECTION)
            .child(separator(self.colors))
            .child(answer);
        Some(
            answer_group
                .w_full()
                .items_center()
                .pad_b(Space::BLOCK)
                .child(answer_body),
        )
    }

    fn stage_panel(&self, metrics: &StageMetrics, content: El) -> El {
        let review = self.review;
        let mut kit = self.state.kit();
        kit.c.border_base = self.colors.surface1;
        let viewport = col()
            .key("review-stage-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .scroll_margin(Space::BLOCK.px())
            .scroll_edge_fade(Space::BLOCK.px())
            .child(content);
        let scroll = rune_kit::scroll_bar(
            &kit,
            "review-stage-scroll-area",
            "review-stage-scroll",
            viewport,
        )
        .w_full()
        .grow(1.0)
        .min_h(0.0);
        land_whole(
            col()
                .key(format!(
                    "review-stage-{}-{}",
                    metrics.card_id, review.animation_seq
                ))
                .w(self.card_width)
                .h(self.stage_height)
                .pad(stage_padding(self.stage_height))
                .rounded(Rounding::Stage)
                .clipped(Rounding::Stage)
                .fill(self.colors.surface0)
                .child(scroll),
        )
    }
}

impl State {
    pub fn view(state: &AppState, cx: &Cx<AppState>) -> El {
        ReviewScreen::new(state, cx).render()
    }
}

#[cfg(test)]
mod tests {
    use super::{CARD_TEXT_SCALE, stage_text_size};
    use crate::card_view::{MIN_READABLE_STAGE_TEXT_SIZE, MIN_STAGE_TEXT_SIZE};

    #[test]
    fn readable_floor_applies_after_card_text_scale() {
        let floor = MIN_READABLE_STAGE_TEXT_SIZE;
        assert_eq!(stage_text_size(floor), floor);
        assert_eq!(stage_text_size(MIN_STAGE_TEXT_SIZE), MIN_STAGE_TEXT_SIZE);
        assert!((stage_text_size(40.0) - 40.0 * CARD_TEXT_SCALE).abs() < 0.001);
    }
}
