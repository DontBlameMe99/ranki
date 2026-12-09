//! Image occlusion: mask geometry from a field, drawn over the note image.

use ranki_model::{
    cloze_ordinal,
    image_occlusion::{ImageOcclusionField, ShapeKind},
    occlusion::{parse_ratio, parse_scale},
    parse_image_occlusion_field,
};
use rune::{
    Color, El, LineCap, Shape, SurfaceFit, TextStyle, canvas_with, el, text,
};

use crate::app::State as AppState;
use crate::card_view::content::Side;
use crate::card_view::media::{MediaRef, media_path, picture_size};
use crate::card_view::render::Rendered;
use crate::theme::{Bordered, OVERLAY_BORDER_WIDTH, Palette, Rounding, alpha};

/// Occlusion overlay with image-relative coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskOverlay {
    pub shape: ShapeKind,
    pub ordinals: Vec<u32>,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub points: Vec<(f32, f32)>,
    pub text: Option<String>,
    /// Label height as a fraction of the image height.
    pub font_size: f32,
    pub occlude_inactive: bool,
    pub active: bool,
}

/// Parses image-occlusion shapes for a card side.
#[must_use]
pub fn occlusion_overlays(
    occlusion: &str,
    ordinal: u16,
    side: Side,
) -> Vec<MaskOverlay> {
    let ImageOcclusionField { shapes, .. } =
        parse_image_occlusion_field(occlusion);
    shapes
        .into_iter()
        .map(|mask| {
            let active = mask
                .ordinals
                .iter()
                .any(|number| cloze_ordinal(*number) == Some(ordinal));
            let property = |key: &str| {
                mask.properties.get(key).and_then(|v| parse_ratio(v))
            };
            let left = property("left").unwrap_or(0.0);
            let top = property("top").unwrap_or(0.0);
            // An ellipse is stored as its radii, without a box.
            let width = property("width").unwrap_or_else(|| {
                property("rx").map_or(0.2, |radius| radius * 2.0)
            });
            let height = property("height").unwrap_or_else(|| {
                property("ry").map_or(0.1, |radius| radius * 2.0)
            });
            let points = mask
                .properties
                .get("points")
                .map(|value| parse_points(value))
                .unwrap_or_default();
            let text = mask.properties.get("text").cloned();
            let font_size = property("fs").unwrap_or(0.05)
                * mask
                    .properties
                    .get("scale")
                    .and_then(|value| parse_scale(value))
                    .unwrap_or(1.0);
            let occlude_inactive =
                mask.properties.get("oi").is_some_and(|v| v == "1");
            MaskOverlay {
                shape: mask.shape,
                ordinals: mask.ordinals,
                left,
                top,
                width,
                height,
                points,
                text,
                font_size,
                occlude_inactive,
                active,
            }
        })
        .filter(|mask| match side {
            // A label is part of the picture, so every side shows it.
            Side::Question => true,
            Side::Answer => {
                mask.active
                    || mask.occlude_inactive
                    || mask.shape == ShapeKind::Text
            }
        })
        .collect()
}

fn parse_points(text: &str) -> Vec<(f32, f32)> {
    text.split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            Some((parse_ratio(x)?, parse_ratio(y)?))
        })
        .collect()
}

fn pixels_of((width, height): (u32, u32)) -> (f32, f32) {
    let length =
        |value: u32| f32::from(u16::try_from(value).unwrap_or(u16::MAX));
    (length(width), length(height))
}

/// The occlusion image with its masks, fitted inside `max_width` and `height`.
///
/// Guessing fills the hidden shapes, `reveal` outlines every shape instead.
pub fn occlusion_media(
    state: &AppState,
    rendered: &Rendered,
    image: &MediaRef,
    colors: Palette,
    height: f32,
    max_width: f32,
    reveal: bool,
) -> El {
    let media_dir = &state.options.paths.media_dir;
    let path = media_path(media_dir, &image.name);
    let loaded =
        state
            .images
            .as_ref()
            .zip(path.clone())
            .map(|(images, path)| {
                (
                    images.file(path, height, 1.0),
                    state.options.paths.media_dir.clone(),
                )
            });
    // The masks are fractions of the picture, so its shape has to be known
    // before they draw. A card that carries its own size wins; otherwise the
    // decoder applies EXIF orientation, and the header answers the first frames,
    // when the decoder has nothing yet.
    let natural = rendered
        .occlusion_size
        .or_else(|| {
            loaded
                .as_ref()
                .and_then(|(image, _)| image.size())
                .map(|[w, h]| pixels_of((w, h)))
        })
        .or_else(|| path.as_deref().and_then(picture_size).map(pixels_of));
    // Without a size the box is the widest the stage allows, and the picture is
    // letterboxed inside it.
    let (width, fitted) =
        natural.map_or((max_width, height), |(natural_w, natural_h)| {
            let natural_w = natural_w.max(1.0);
            let natural_h = natural_h.max(1.0);
            let scale = (max_width / natural_w).min(height / natural_h);
            (natural_w * scale, natural_h * scale)
        });
    let picture = loaded
        .as_ref()
        .map(|(image, _)| {
            el().w(width)
                .h(fitted)
                .pixels_fit(image.pixels(), SurfaceFit::Fit)
        })
        .unwrap_or_else(|| el().w(width).h(fitted).fill(colors.surface0));
    el().w(width)
        .h(fitted)
        // The box changes shape when the decoder size replaces the header size.
        .instant_changes()
        .child(picture)
        .child(occlusion_layer(
            &rendered.masks,
            colors,
            reveal,
            width,
            fitted,
        ))
}

/// Fill and border for one mask, or `None` when the mask stays hidden on this
/// side.
///
/// Guessing covers the mask the card asks for in red and every other mask
/// drawn with it in the quiet surface ink, so the guessed one reads as the
/// target. The revealed side drops the cover and leaves the same shapes as
/// outlines: the guessed one keeps its red, the others keep the dark rim they
/// were covered in.
fn mask_paint(
    mask: &MaskOverlay,
    colors: Palette,
    reveal: bool,
) -> Option<(Color, Color)> {
    if reveal {
        return Some(if mask.active {
            (alpha(colors.red, 0.30), colors.red)
        } else {
            (Color::TRANSPARENT, colors.crust)
        });
    }
    if mask.active {
        Some((colors.red, colors.red))
    } else if mask.occlude_inactive {
        Some((colors.surface1, colors.crust))
    } else {
        None
    }
}

/// Occlusion shapes over an image, in image-relative coordinates.
#[must_use]
pub fn occlusion_layer(
    masks: &[MaskOverlay],
    colors: Palette,
    reveal: bool,
    width: f32,
    height: f32,
) -> El {
    let mut layer = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    for mask in masks {
        if mask.shape == ShapeKind::Text {
            // Anki draws a label as dark text on a white box, whatever the
            // card and the picture look like.
            let label = mask.text.clone().unwrap_or_default();
            let size = (mask.font_size * height).max(4.0);
            layer = layer.child(
                text(label)
                    .absolute(mask.left * width, mask.top * height)
                    .font(TextStyle::new(size, 400.0))
                    .color(rune::Color::BLACK)
                    .fill(rune::Color::WHITE),
            );
            continue;
        }
        let Some((fill, border)) = mask_paint(mask, colors, reveal) else {
            continue;
        };
        if mask.shape == ShapeKind::Polygon && !mask.points.is_empty() {
            let points = mask
                .points
                .iter()
                .map(|(x, y)| [*x * width, *y * height])
                .collect::<Vec<_>>();
            let shape = Shape::new().fill(points.clone(), fill).stroke_with(
                points,
                true,
                OVERLAY_BORDER_WIDTH,
                LineCap::Butt,
                border,
            );
            layer = layer.child(canvas_with(move |_, _| shape.clone()).pin(
                Some(0.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ));
            continue;
        }
        let mut shape = el()
            .absolute(mask.left * width, mask.top * height)
            .size(mask.width * width, mask.height * height)
            .fill(fill)
            .border(OVERLAY_BORDER_WIDTH, border);
        if mask.shape == ShapeKind::Ellipse {
            shape = shape.rounded(Rounding::Pill);
        } else {
            shape = shape.rounded(Rounding::Mark);
        }
        layer = layer.child(shape);
    }
    layer
}

#[cfg(test)]
mod tests {
    use ranki_model::image_occlusion::ShapeKind;
    use rune::Color;

    use super::{MaskOverlay, mask_paint, occlusion_overlays};
    use crate::card_view::content::Side;
    use crate::theme::mocha;

    fn mask() -> MaskOverlay {
        MaskOverlay {
            shape: ShapeKind::Rect,
            ordinals: vec![1],
            left: 0.1,
            top: 0.1,
            width: 0.2,
            height: 0.2,
            points: Vec::new(),
            text: None,
            font_size: 0.05,
            occlude_inactive: false,
            active: false,
        }
    }

    fn guess() -> MaskOverlay {
        MaskOverlay {
            active: true,
            ..mask()
        }
    }

    fn other() -> MaskOverlay {
        MaskOverlay {
            occlude_inactive: true,
            ..mask()
        }
    }

    #[test]
    fn guess_covers_every_mask_in_the_hide_all_mode() {
        let colors = mocha();
        let (fill, border) =
            mask_paint(&guess(), colors, false).expect("the guess is covered");
        assert_eq!(fill, colors.red, "the mask to guess is the red one");
        assert_eq!(border, colors.red, "its rim matches the cover");
        let (fill, border) = mask_paint(&other(), colors, false)
            .expect("the other masks are covered");
        assert_eq!(
            fill, colors.surface1,
            "the other masks stay covered in the quiet ink"
        );
        assert_eq!(border, colors.crust, "the other covers keep the dark rim");
    }

    #[test]
    fn the_revealed_guess_is_red_and_the_others_stay_quiet() {
        let colors = mocha();
        let (fill, border) =
            mask_paint(&guess(), colors, true).expect("the guess is outlined");
        assert_eq!(border, colors.red);
        assert!(fill.a < 0.5, "the guess reveals the picture under it");
        let (fill, border) = mask_paint(&other(), colors, true)
            .expect("the other masks outline");
        assert_eq!(fill, Color::TRANSPARENT);
        assert_eq!(
            border, colors.crust,
            "the other areas keep the rim they were covered in"
        );
    }

    #[test]
    fn a_single_mask_mode_draws_only_the_mask_it_asks_for() {
        let field = concat!(
            "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2}}<br>",
            "{{c2::image-occlusion:rect:left=0.4:top=0.1:width=0.2:height=0.2}}<br>",
            "{{c3::image-occlusion:rect:left=0.7:top=0.1:width=0.2:height=0.2}}",
        );
        assert_eq!(
            occlusion_overlays(field, 1, Side::Question).len(),
            3,
            "the question can draw every parsed shape"
        );
        let answer = occlusion_overlays(field, 1, Side::Answer);
        assert_eq!(answer.len(), 1, "only the guessed mask is left to reveal");
        assert!(answer[0].active);
    }

    #[test]
    fn ellipses_read_their_radii_and_labels_show_on_both_sides() {
        let field = concat!(
            "{{c1::image-occlusion:ellipse:left=0.4:top=0.1:rx=0.08:ry=0.06}}<br>",
            "{{c0::image-occlusion:text:left=0.05:top=0.05:text=Title:scale=1:fs=0.06}}"
        );
        let question = occlusion_overlays(field, 0, Side::Question);
        assert_eq!(question.len(), 2);
        let ellipse = &question[0];
        assert_eq!(ellipse.shape, ShapeKind::Ellipse);
        assert!((ellipse.width - 0.16).abs() < 1e-6, "{ellipse:?}");
        assert!((ellipse.height - 0.12).abs() < 1e-6, "{ellipse:?}");
        assert!(ellipse.active, "the first card covers the ellipse");
        let label = &question[1];
        assert!((label.font_size - 0.06).abs() < 1e-6);
        assert_eq!(label.text.as_deref(), Some("Title"));

        let answer = occlusion_overlays(field, 0, Side::Answer);
        assert_eq!(
            answer.len(),
            2,
            "the guessed ellipse and the label stay on the answer"
        );
        let other = occlusion_overlays(field, 1, Side::Answer);
        assert_eq!(other.len(), 1, "another card keeps the ellipse hidden");
        assert_eq!(other[0].shape, ShapeKind::Text);
    }

    #[test]
    fn polygons_keep_the_outline_they_store() {
        let field = "{{c2::image-occlusion:polygon:left=0.2:top=0.2:points=0.2,0.2 0.6,0.2 0.4,0.6}}";
        let masks = occlusion_overlays(field, 1, Side::Answer);
        assert_eq!(masks.len(), 1);
        assert_eq!(masks[0].shape, ShapeKind::Polygon);
        assert_eq!(masks[0].points, [(0.2, 0.2), (0.6, 0.2), (0.4, 0.6)]);
    }
}
