use rune::TextStyle;
use rune::text::{RichLayoutOptions, measure_with};

use crate::theme::Space;
use crate::{card_view::render::Rendered, theme};

pub const MIN_STAGE_TEXT_SIZE: f32 = 12.0;

fn body_height(card: &Rendered, size: f32, width: f32) -> f32 {
    let style = TextStyle::new(size, 400.0);
    let options = RichLayoutOptions::new().wrap_anywhere();
    let mut lines = 0.0;
    let mut height = 0.0;
    for line in card.text.lines().filter(|line| !line.trim().is_empty()) {
        lines += 1.0;
        height += measure_with(line, &[], style, Some(width), options).1;
    }
    (height + (lines - 1.0) * Space::GROUP.px()).max(0.0)
}

const TYPEANS_HEIGHT: f32 = 72.0;

fn fit_size(height: impl Fn(f32) -> f32, available: f32, max: f32) -> f32 {
    let (mut small, mut large) = (MIN_STAGE_TEXT_SIZE, max);
    if height(small) > available {
        return small;
    }
    if height(large) <= available {
        return large;
    }
    for _ in 0..8 {
        let middle = f32::midpoint(small, large);
        if height(middle) <= available {
            small = middle;
        } else {
            large = middle;
        }
    }
    small
}

const MAX_STAGE_TEXT_SIZE: f32 = 84.0;

pub struct StageSizing<'a> {
    question: Option<&'a Rendered>,
    answer: Option<&'a Rendered>,
    stage_height: f32,
    stage_width: f32,
    answer_visible: bool,
}

impl<'a> StageSizing<'a> {
    #[must_use]
    pub const fn new(
        question: Option<&'a Rendered>,
        answer: Option<&'a Rendered>,
        stage_height: f32,
    ) -> Self {
        Self {
            question,
            answer,
            stage_height,
            stage_width: 0.0,
            answer_visible: false,
        }
    }

    #[must_use]
    pub const fn width(mut self, stage_width: f32) -> Self {
        self.stage_width = stage_width;
        self
    }

    #[must_use]
    pub const fn answer_visible(mut self, answer_visible: bool) -> Self {
        self.answer_visible = answer_visible;
        self
    }
    fn body_total(&self, size: f32, width: f32) -> f32 {
        let mut total = 0.0;
        if let Some(card) = self.question {
            total += body_height(card, size, width);
        }
        if self.answer_visible
            && let Some(card) = self.answer
        {
            total += body_height(card, size, width);
        }
        total
    }

    #[must_use]
    pub fn sizes(self) -> (f32, Option<f32>) {
        let media = |card: &Rendered| {
            !card.media.is_empty()
                || !card.masks.is_empty()
                || card.occlusion.is_some()
        };
        let with_media = self.question.is_some_and(media)
            || (self.answer_visible && self.answer.is_some_and(media));
        let typing = self.question.is_some_and(|card| card.typing.is_some())
            || (self.answer_visible
                && self.answer.is_some_and(|card| card.typing.is_some()));
        let available = (self.stage_height
            * if with_media {
                0.42
            } else if self.answer_visible {
                0.52
            } else {
                0.68
            })
            - if typing { TYPEANS_HEIGHT } else { 0.0 };
        let width =
            (self.stage_width - 2.0 * theme::STAGE_PADDING.px()).max(0.0);
        let desktop = theme::STAGE_WIDTH - 2.0 * theme::STAGE_PADDING.px();
        let column = (width / desktop * MAX_STAGE_TEXT_SIZE)
            .clamp(MIN_STAGE_TEXT_SIZE, MAX_STAGE_TEXT_SIZE);
        let revealed = if self.answer_visible {
            40.0
        } else {
            MAX_STAGE_TEXT_SIZE
        };
        let max = revealed.min(column);
        let height = |size| self.body_total(size, width);
        let fit_max = self
            .question
            .map_or(max, |card| card.css.scaled_size(max))
            .max(MIN_STAGE_TEXT_SIZE);
        let fitted = fit_size(height, available, fit_max);
        let question_size = fitted.clamp(MIN_STAGE_TEXT_SIZE, fit_max);
        let answer_size = self
            .answer_visible
            .then(|| fitted.clamp(MIN_STAGE_TEXT_SIZE, 32.0))
            .map(|size| {
                self.answer.map_or(size, |card| card.css.scaled_size(size))
            });
        (question_size, answer_size)
    }
}

#[must_use]
pub const fn image_height(stage_height: f32) -> f32 {
    (stage_height * 0.38).clamp(96.0, 180.0)
}

#[must_use]
pub fn occlusion_image_height(stage_height: f32) -> f32 {
    (stage_height * 0.5).clamp(96.0, 400.0)
}
