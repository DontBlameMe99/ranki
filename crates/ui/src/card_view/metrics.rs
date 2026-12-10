//! Stage metrics: how large a card body may draw in one review frame.

use rune::TextStyle;
use rune::text::{RichLayoutOptions, measure_with};

use crate::theme::Space;
use crate::{card_view::render::Rendered, theme};

/// Smallest card text size. Longer bodies scroll instead of shrinking below it.
pub const MIN_STAGE_TEXT_SIZE: f32 = 12.0;

/// Height one body takes at `size` in `width` points: an element per line as
/// the body draws them, breaking inside a word that cannot fit, one stage gap
/// between lines.
///
/// Lines measure as proportional text. Inline code draws mono and math draws as
/// a picture, so a line holding either can wrap taller than this says.
fn body_height(card: &Rendered, size: f32, width: f32) -> f32 {
    let style = TextStyle::new(size, 400.0);
    let options = RichLayoutOptions::new().wrap_anywhere();
    let mut lines = 0.0;
    let mut height = 0.0;
    // A line that draws no ink takes no row, and the body draws it too. A
    // whitespace-only line still draws when it carries a background or a link,
    // which only the body's pieces know, so this fit does not charge for it.
    for line in card.text.lines().filter(|line| !line.trim().is_empty()) {
        lines += 1.0;
        height += measure_with(line, &[], style, Some(width), options).1;
    }
    (height + (lines - 1.0) * Space::GROUP.px()).max(0.0)
}

/// Room a typing card spends on its answer box, or on the comparison that
/// replaces it, plus the gap above it. The text shrinks so the box stays on
/// the stage instead of scrolling below it.
const TYPEANS_HEIGHT: f32 = 72.0;

/// Largest text size under `max` whose bodies fit `available` points.
///
/// `height` gives how tall the bodies run at a size, measured as they wrap.
/// Halving the range lands within a third of a point in eight measurements,
/// and the text system hands back its recent measurements from a cache.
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

/// Largest card text at the desktop stage. Narrower stages cap text to their
/// share of the desktop column, so a phone keeps a word whole instead of
/// stacking it over several lines.
const MAX_STAGE_TEXT_SIZE: f32 = 84.0;

/// Sizes question and answer text for one review stage frame.
///
/// Both halves share one budget when the answer shows, so a long question and a
/// long answer shrink together instead of each claiming the whole stage.
#[must_use]
pub fn stage_text_sizes(
    question: Option<&Rendered>,
    answer: Option<&Rendered>,
    stage_height: f32,
    stage_width: f32,
    answer_visible: bool,
) -> (f32, Option<f32>) {
    let media = |card: &Rendered| {
        !card.media.is_empty()
            || !card.masks.is_empty()
            || card.occlusion.is_some()
    };
    let with_media = question.is_some_and(media)
        || (answer_visible && answer.is_some_and(media));
    let typing = question.is_some_and(|card| card.typing.is_some())
        || (answer_visible && answer.is_some_and(|card| card.typing.is_some()));
    // Showing both halves spends part of the stage on the separator and gaps.
    let available = (stage_height
        * if with_media {
            0.42
        } else if answer_visible {
            0.52
        } else {
            0.68
        })
        - if typing { TYPEANS_HEIGHT } else { 0.0 };
    let width = (stage_width - 2.0 * theme::STAGE_PADDING.px()).max(0.0);
    let desktop = theme::STAGE_WIDTH - 2.0 * theme::STAGE_PADDING.px();
    let column = (width / desktop * MAX_STAGE_TEXT_SIZE)
        .clamp(MIN_STAGE_TEXT_SIZE, MAX_STAGE_TEXT_SIZE);
    let revealed = if answer_visible {
        40.0
    } else {
        MAX_STAGE_TEXT_SIZE
    };
    let max = revealed.min(column);
    let height = |size: f32| {
        let mut total = 0.0;
        if let Some(card) = question {
            total += body_height(card, size, width);
        }
        if answer_visible && let Some(card) = answer {
            total += body_height(card, size, width);
        }
        total
    };
    // The question CSS size raises the ceiling the fit searches under,
    // so larger card text still fits the stage height instead of
    // overflowing it.
    let fit_max = question
        .map_or(max, |card| card.css.scaled_size(max))
        .max(MIN_STAGE_TEXT_SIZE);
    let fitted = fit_size(height, available, fit_max);
    let question_size = fitted.clamp(MIN_STAGE_TEXT_SIZE, fit_max);
    let answer_size = answer_visible
        .then(|| fitted.clamp(MIN_STAGE_TEXT_SIZE, 32.0))
        .map(|size| answer.map_or(size, |card| card.css.scaled_size(size)));
    (question_size, answer_size)
}

/// Media height inside a review stage.
#[must_use]
pub const fn image_height(stage_height: f32) -> f32 {
    (stage_height * 0.38).clamp(96.0, 180.0)
}

/// Image-occlusion picture height inside a review stage.
///
/// The picture is the card, and its masks have to stay legible, so it takes half
/// the stage. Short card text still fits below it; longer text scrolls.
#[must_use]
pub fn occlusion_image_height(stage_height: f32) -> f32 {
    (stage_height * 0.5).clamp(96.0, 400.0)
}

#[cfg(test)]
mod tests {
    use super::stage_text_sizes;
    use crate::card_view::css::CardCss;
    use crate::card_view::render::Rendered;

    fn sized(css: &str) -> Rendered {
        Rendered {
            text: String::from("Hello"),
            css: CardCss::parse(css),
            ..Rendered::default()
        }
    }

    #[test]
    fn css_font_size_scales_the_stage_size() {
        let plain = sized(".card { font-size: 20px; }");
        let large = sized(".card { font-size: 40px; }");
        let (plain_size, _) =
            stage_text_sizes(Some(&plain), None, 800.0, 1280.0, false);
        let (large_size, _) =
            stage_text_sizes(Some(&large), None, 800.0, 1280.0, false);
        assert!(large_size > plain_size, "{large_size} <= {plain_size}");
    }
}
