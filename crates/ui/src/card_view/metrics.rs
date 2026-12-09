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
    let fitted = fit_size(height, available, max);
    let question_size = fitted.clamp(MIN_STAGE_TEXT_SIZE, max);
    let answer_size =
        answer_visible.then(|| fitted.clamp(MIN_STAGE_TEXT_SIZE, 32.0));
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
    use crate::theme::Space;

    use super::{
        MIN_STAGE_TEXT_SIZE, occlusion_image_height, stage_text_sizes,
    };
    use crate::card_view::{
        media::{MediaKind, MediaRef},
        render::Rendered,
    };

    #[test]
    fn an_occlusion_picture_takes_half_the_stage() {
        assert_eq!(occlusion_image_height(490.0), 245.0);
        assert_eq!(occlusion_image_height(0.0), 96.0);
        assert_eq!(occlusion_image_height(2000.0), 400.0);
    }

    fn body(text: &str, image: bool) -> Rendered {
        Rendered {
            text: text.to_owned(),
            media: if image {
                vec![MediaRef {
                    kind: MediaKind::Image,
                    name: String::from("flag.png"),
                }]
            } else {
                Vec::new()
            },
            ..Rendered::default()
        }
    }

    #[test]
    fn longer_card_text_never_gets_a_larger_size() {
        let prose = "the subjunctive mood survives in Spanish subordinate ";
        let short = body(prose, false);
        let medium = body(&prose.repeat(6), false);
        let long = body(&prose.repeat(24), false);
        let (short_size, _) =
            stage_text_sizes(Some(&short), None, 490.0, 1064.0, false);
        let (medium_size, _) =
            stage_text_sizes(Some(&medium), None, 490.0, 1064.0, false);
        let (long_size, _) =
            stage_text_sizes(Some(&long), None, 490.0, 1064.0, false);
        assert!(short_size > medium_size);
        assert!(medium_size > long_size);
    }

    #[test]
    fn wider_glyphs_ask_for_a_smaller_size() {
        let narrow = body(&"ii ".repeat(120), false);
        let wide = body(&"WW ".repeat(120), false);
        let (narrow_size, _) =
            stage_text_sizes(Some(&narrow), None, 490.0, 1064.0, false);
        let (wide_size, _) =
            stage_text_sizes(Some(&wide), None, 490.0, 1064.0, false);
        assert!(
            wide_size < narrow_size,
            "wide glyphs wrap sooner: {wide_size} against {narrow_size}"
        );
    }

    #[test]
    fn the_stage_caps_question_and_answer_sizes() {
        let question = body("x", false);
        let answer = body("y", false);
        let (hidden, none) =
            stage_text_sizes(Some(&question), None, 490.0, 1064.0, false);
        assert_eq!(hidden, 84.0);
        assert!(none.is_none());
        let (shown, revealed) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            true,
        );
        assert_eq!(shown, 40.0);
        assert_eq!(revealed, Some(32.0));
    }

    #[test]
    fn a_phone_stage_caps_text_below_the_desktop_size() {
        let word = body("Elektrizitätswerk", false);
        let (desktop, _) =
            stage_text_sizes(Some(&word), None, 490.0, 1064.0, false);
        let (phone, _) =
            stage_text_sizes(Some(&word), None, 510.0, 326.0, false);
        assert_eq!(desktop, 84.0);
        assert!(
            phone < desktop / 3.0,
            "a phone draws the word at {phone}pt against {desktop}pt"
        );
        let width = 326.0 - 2.0 * crate::theme::STAGE_PADDING.px();
        let height = super::body_height(&word, phone, width);
        assert!(
            height <= phone * 1.3,
            "the word still breaks at {phone}pt, taking {height}pt"
        );
    }

    #[test]
    fn answer_media_does_not_shrink_a_hidden_question() {
        let question = body(&"x".repeat(120), false);
        let answer = body(&"y".repeat(120), true);
        let plain = body(&"y".repeat(120), false);
        let (without, _) = stage_text_sizes(
            Some(&question),
            Some(&plain),
            490.0,
            1064.0,
            false,
        );
        let (with, _) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            false,
        );
        assert_eq!(without, with);
    }

    #[test]
    fn hard_line_breaks_fit_the_stage() {
        let field = vec!["x".repeat(30); 3].join("\n");
        let question = body(&field, false);
        let answer = body(&field, false);
        let (question_size, answer_size) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            true,
        );
        let lines = 3.0 * (question_size + answer_size.unwrap()) * 1.25;
        let gaps = 2.0 * 2.0 * Space::GROUP.px();
        assert!(
            lines + gaps <= 490.0 * 0.52 + 0.01,
            "lines take {lines} and gaps {gaps}"
        );
    }

    #[test]
    fn a_blank_line_costs_nothing() {
        let paragraph = "the subjunctive mood survives in subordinate clauses";
        let line = body(paragraph, false);
        let stacked = body(&format!("{paragraph}\n{paragraph}"), false);
        let height = |card: &Rendered| super::body_height(card, 24.0, 1064.0);
        for (kind, blank) in [("empty", ""), ("whitespace", " \t ")] {
            let spaced =
                body(&format!("{paragraph}\n{blank}\n{paragraph}"), false);
            assert!(
                (height(&spaced) - height(&stacked)).abs() < 0.01,
                "a {kind} line draws no row, so it takes the same room as a \
                 plain line break: {}pt against {}pt",
                height(&spaced) - height(&line),
                height(&stacked) - height(&line)
            );
        }
    }

    #[test]
    fn a_typing_card_leaves_room_for_its_answer_box() {
        let question = "x".repeat(200);
        let typed = Rendered {
            typing: Some(crate::card_view::typing::Typing {
                combining: true,
                expected: String::from("Paris"),
            }),
            ..body(&question, false)
        };
        let plain = body(&question, false);
        let (with_box, _) =
            stage_text_sizes(Some(&typed), None, 490.0, 1064.0, false);
        let (without_box, _) =
            stage_text_sizes(Some(&plain), None, 490.0, 1064.0, false);
        assert!(
            with_box < without_box,
            "the box takes room from the question: {with_box} against {without_box}"
        );
    }

    #[test]
    fn long_card_text_stays_readable() {
        let long = body(&"x".repeat(4000), false);
        let (question, answer) =
            stage_text_sizes(Some(&long), Some(&long), 490.0, 320.0, true);
        assert_eq!(question, MIN_STAGE_TEXT_SIZE);
        assert_eq!(answer, Some(MIN_STAGE_TEXT_SIZE));
        let (hidden, _) =
            stage_text_sizes(Some(&long), None, 320.0, 320.0, false);
        assert_eq!(hidden, MIN_STAGE_TEXT_SIZE);
    }
}
