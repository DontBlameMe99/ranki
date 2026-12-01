//! Stage metrics: how large a card body may draw in one review frame.

use crate::card_view::render::Rendered;

/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.25;

#[expect(
    clippy::cast_precision_loss,
    reason = "a card never carries more characters than f32 holds exactly"
)]
fn glyph_count(card: &Rendered) -> f32 {
    card.text.chars().count() as f32
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a card never carries more lines than f32 holds exactly"
)]
fn line_count(card: &Rendered) -> f32 {
    card.text.lines().count() as f32
}

/// Largest text size whose wrapped lines still fit a stage area.
fn fit_size(characters: f32, available: f32, width: f32) -> f32 {
    if characters <= 0.0 {
        return f32::INFINITY;
    }
    // Wrapped height grows with the square of the size: height = characters *
    // 0.62 * 1.25 * size^2 / width, so the fitting size is the square root.
    (available * width / (0.775 * characters)).max(0.0).sqrt()
}

/// Smallest card text size. Longer bodies scroll instead of shrinking below it.
pub const MIN_STAGE_TEXT_SIZE: f32 = 16.0;

/// Room a typing card spends on its answer box, or on the comparison that
/// replaces it, plus the gap above it. The text shrinks so the box stays on
/// the stage instead of scrolling below it.
const TYPEANS_HEIGHT: f32 = 72.0;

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
    let characters = |card: Option<&Rendered>| card.map_or(0.0, glyph_count);
    let lines = |card: Option<&Rendered>| card.map_or(0.0, line_count);
    let question_chars = characters(question);
    let answer_chars = characters(answer);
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
    let width = (stage_width - 2.0 * crate::theme::STAGE_PADDING).max(0.0);
    let shared = if answer_visible {
        question_chars + answer_chars
    } else {
        question_chars
    };
    let shared_lines = if answer_visible {
        lines(question) + lines(answer)
    } else {
        lines(question)
    };
    // A hard line break costs a full line whatever the glyph count says. Lines
    // that also wrap can overshoot by one line each; the panel clip takes that.
    let by_lines = if shared_lines > 0.0 {
        available / (LINE_HEIGHT * shared_lines)
    } else {
        f32::INFINITY
    };
    let fitted = fit_size(shared, available, width).min(by_lines);
    let question_size = fitted.clamp(
        MIN_STAGE_TEXT_SIZE,
        if answer_visible { 40.0 } else { 84.0 },
    );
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
    use super::{occlusion_image_height, stage_text_sizes};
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
        let long = "x".repeat(2000);
        let short = body("x", false);
        let medium = body(&"x".repeat(200), false);
        let long = body(&long, false);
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
        let field = vec!["x".repeat(30); 6].join("\n");
        let question = body(&field, false);
        let answer = body(&field, false);
        let (question_size, answer_size) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            true,
        );
        let total = (question_size + answer_size.unwrap()) * 1.25 * 6.0;
        assert!(total <= 490.0 * 0.52 + 0.01, "lines take {total}");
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
        assert_eq!(question, 16.0);
        assert_eq!(answer, Some(16.0));
        let (hidden, _) =
            stage_text_sizes(Some(&long), None, 320.0, 320.0, false);
        assert_eq!(hidden, 16.0);
    }
}
