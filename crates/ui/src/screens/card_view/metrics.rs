use rune::TextStyle;
use rune::text::{RichLayoutOptions, measure_with};

use crate::theme::Space;

use super::media::{self, MediaKind};
use crate::{card_view::render::Rendered, theme};

pub const MIN_STAGE_TEXT_SIZE: f32 = 12.0;

pub const MIN_READABLE_STAGE_TEXT_SIZE: f32 = 20.0;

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
// Separator row, gap and bottom pad around an answer.
const ANSWER_CHROME_HEIGHT: f32 = 56.0;

fn fit_size(height: impl Fn(f32) -> f32, available: f32, max: f32) -> f32 {
    let floor = MIN_READABLE_STAGE_TEXT_SIZE
        .min(max)
        .max(MIN_STAGE_TEXT_SIZE);
    if height(floor) > available {
        return floor;
    }
    if height(max) <= available {
        return max;
    }
    let (mut small, mut large) = (floor, max);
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

fn media_height(card: &Rendered, stage_height: f32) -> f32 {
    let image_h = image_height(300.0);
    let mut entries = 0.0;
    let mut height = 0.0;
    if card.occlusion.is_some() && !card.masks.is_empty() {
        height += occlusion_image_height(stage_height);
        entries += 1.0;
    }
    for item in &card.media {
        if Some(item) == card.occlusion.as_ref() {
            continue;
        }
        height += match item.kind {
            MediaKind::Image => image_h,
            MediaKind::Sound | MediaKind::Video => media::ROW_HEIGHT,
        };
        entries += 1.0;
    }
    if entries > 1.0 {
        height += (entries - 1.0) * Space::GROUP.px();
    }
    height
}

fn media_reserve(card: Option<&Rendered>, stage_height: f32) -> f32 {
    let Some(rendered) = card else {
        return 0.0;
    };
    let height = media_height(rendered, stage_height);
    if height > 0.0 {
        height + Space::GROUP.px()
    } else {
        0.0
    }
}

const MAX_STAGE_TEXT_SIZE: f32 = 84.0;

#[derive(Clone, Copy)]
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
    fn media_space(&self) -> f32 {
        let mut total = media_reserve(self.question, self.stage_height);
        if self.answer_visible {
            total += media_reserve(self.answer, self.stage_height);
        }
        total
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
    pub fn answer_taller_than_stage(self) -> bool {
        let Some(answer) = self.answer.filter(|_| self.answer_visible) else {
            return false;
        };
        let (_, Some(size)) = self.sizes() else {
            return false;
        };
        let width =
            (self.stage_width - 2.0 * theme::STAGE_PADDING.px()).max(0.0);
        let viewport =
            (self.stage_height - 2.0 * theme::STAGE_PADDING.px()).max(0.0);
        let answer_height = body_height(answer, size, width)
            + media_reserve(Some(answer), self.stage_height)
            + ANSWER_CHROME_HEIGHT
            + if answer.typing.is_some() {
                TYPEANS_HEIGHT
            } else {
                0.0
            };
        answer_height > viewport
    }

    #[must_use]
    pub fn sizes(self) -> (f32, Option<f32>) {
        let typing = self.question.is_some_and(|card| card.typing.is_some())
            || (self.answer_visible
                && self.answer.is_some_and(|card| card.typing.is_some()));
        let media_space = self.media_space();
        let available = (self.stage_height
            * if self.answer_visible { 0.52 } else { 0.68 })
            - if typing { TYPEANS_HEIGHT } else { 0.0 }
            - media_space;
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

#[cfg(test)]
mod tests {
    use super::{MIN_READABLE_STAGE_TEXT_SIZE, StageSizing, body_height};
    use crate::card_view::render::Rendered;
    use crate::theme;

    fn body(text: &str) -> Rendered {
        Rendered {
            text: text.to_owned(),
            ..Rendered::default()
        }
    }

    const STAGE_HEIGHT: f32 = 426.0;
    const STAGE_WIDTH: f32 = 1064.0;

    fn text_width() -> f32 {
        STAGE_WIDTH - 2.0 * theme::STAGE_PADDING.px()
    }

    #[test]
    fn a_long_question_stops_shrinking_at_the_readable_floor_and_scrolls() {
        let card = body(&"long word ".repeat(120));
        let (size, _) = StageSizing::new(Some(&card), None, STAGE_HEIGHT)
            .width(STAGE_WIDTH)
            .sizes();
        assert_eq!(size, MIN_READABLE_STAGE_TEXT_SIZE);
        assert!(
            body_height(&card, size, text_width()) > STAGE_HEIGHT * 0.68,
            "the floor leaves the body taller than the stage room, so it scrolls"
        );
    }

    #[test]
    fn a_long_answer_stops_shrinking_at_the_readable_floor_and_scrolls() {
        let question = body("front");
        let answer = body(&"long word ".repeat(120));
        let (question_size, answer_size) =
            StageSizing::new(Some(&question), Some(&answer), STAGE_HEIGHT)
                .width(STAGE_WIDTH)
                .answer_visible(true)
                .sizes();
        assert_eq!(question_size, MIN_READABLE_STAGE_TEXT_SIZE);
        assert_eq!(answer_size, Some(MIN_READABLE_STAGE_TEXT_SIZE));
        assert!(
            body_height(&question, question_size, text_width())
                + body_height(
                    &answer,
                    answer_size.unwrap_or_default(),
                    text_width()
                )
                > STAGE_HEIGHT * 0.52,
            "the floor leaves the revealed bodies taller than the stage room, so they scroll"
        );
    }
}
