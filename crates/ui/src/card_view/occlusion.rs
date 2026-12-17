use ranki_model::{
    cloze_ordinal,
    image_occlusion::{ImageOcclusionField, ShapeKind, ShapeMask},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskState {
    Active,
    InactiveOccluding,
    Inactive,
}

impl MaskState {
    const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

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
    pub font_size: f32,
    pub state: MaskState,
}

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
        .map(|mask| overlay_for(&mask, ordinal))
        .filter(|mask| match side {
            Side::Question => true,
            Side::Answer => {
                mask.state != MaskState::Inactive
                    || mask.shape == ShapeKind::Text
            }
        })
        .collect()
}

fn overlay_for(mask: &ShapeMask, ordinal: u16) -> MaskOverlay {
    let active = mask
        .ordinals
        .iter()
        .any(|number| cloze_ordinal(*number) == Some(ordinal));
    let property =
        |key: &str| mask.properties.get(key).and_then(|v| parse_ratio(v));
    let left = property("left").unwrap_or(0.0);
    let top = property("top").unwrap_or(0.0);
    let width = property("width")
        .unwrap_or_else(|| property("rx").map_or(0.2, |radius| radius * 2.0));
    let height = property("height")
        .unwrap_or_else(|| property("ry").map_or(0.1, |radius| radius * 2.0));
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
    let occlude_inactive = mask.properties.get("oi").is_some_and(|v| v == "1");
    MaskOverlay {
        shape: mask.shape,
        ordinals: mask.ordinals.clone(),
        left,
        top,
        width,
        height,
        points,
        text,
        font_size,
        state: if active {
            MaskState::Active
        } else if occlude_inactive {
            MaskState::InactiveOccluding
        } else {
            MaskState::Inactive
        },
    }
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

pub struct OcclusionView<'a> {
    state: &'a AppState,
    rendered: &'a Rendered,
    colors: Palette,
    media: Option<&'a MediaRef>,
    height: f32,
    max_width: f32,
    reveal: bool,
}

impl<'a> OcclusionView<'a> {
    #[must_use]
    pub const fn new(
        state: &'a AppState,
        rendered: &'a Rendered,
        colors: Palette,
    ) -> Self {
        Self {
            state,
            rendered,
            colors,
            media: None,
            height: 0.0,
            max_width: 0.0,
            reveal: false,
        }
    }

    #[must_use]
    pub const fn media(mut self, media: &'a MediaRef) -> Self {
        self.media = Some(media);
        self
    }

    #[must_use]
    pub const fn size(mut self, height: f32, max_width: f32) -> Self {
        self.height = height;
        self.max_width = max_width;
        self
    }

    #[must_use]
    pub const fn reveal(mut self, reveal: bool) -> Self {
        self.reveal = reveal;
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let path = self.media.and_then(|image| {
            media_path(&self.state.options.paths.media_dir, &image.name)
        });
        let loaded = self.state.images.as_ref().zip(path.clone()).map(
            |(images, image_path)| {
                (
                    images.file(image_path, self.height, 1.0),
                    self.state.options.paths.media_dir.clone(),
                )
            },
        );
        let natural = loaded
            .as_ref()
            .and_then(|(image, _)| image.size())
            .map(|[w, h]| pixels_of((w, h)))
            .or_else(|| path.as_deref().and_then(picture_size).map(pixels_of));
        let (width, fitted) = natural.map_or(
            (self.max_width, self.height),
            |(natural_width, natural_height)| {
                let width_base = natural_width.max(1.0);
                let height_base = natural_height.max(1.0);
                let scale = (self.max_width / width_base)
                    .min(self.height / height_base);
                (width_base * scale, height_base * scale)
            },
        );
        let picture = loaded.as_ref().map_or_else(
            || el().w(width).h(fitted).fill(self.colors.surface0),
            |(image, _)| {
                el().w(width)
                    .h(fitted)
                    .pixels_fit(image.pixels(), SurfaceFit::Fit)
            },
        );
        el().w(width)
            .h(fitted)
            .instant_changes()
            .child(picture)
            .child(self.layer(&self.rendered.masks, (width, fitted)))
    }

    fn layer(&self, masks: &[MaskOverlay], size: (f32, f32)) -> El {
        let mut layer = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
        for element in masks.iter().filter_map(|mask| self.element(mask, size))
        {
            layer = layer.child(element);
        }
        layer
    }
}

impl OcclusionView<'_> {
    fn element(&self, mask: &MaskOverlay, size: (f32, f32)) -> Option<El> {
        if mask.shape == ShapeKind::Text {
            return Some(Self::label(mask, size));
        }
        let paint = mask_paint(mask, self.colors, self.reveal)?;
        if mask.shape == ShapeKind::Polygon && !mask.points.is_empty() {
            return Some(polygon(mask, size, paint));
        }
        Some(rectangle(mask, size, paint))
    }

    fn label(mask: &MaskOverlay, size: (f32, f32)) -> El {
        // Anki draws a label as dark text on a white box, whatever the card looks like.
        let label = mask.text.clone().unwrap_or_default();
        let font_size = (mask.font_size * size.1).max(4.0);
        text(label)
            .absolute(mask.left * size.0, mask.top * size.1)
            .font(TextStyle::new(font_size, 400.0))
            .color(rune::Color::BLACK)
            .fill(rune::Color::WHITE)
    }
}

fn polygon(mask: &MaskOverlay, size: (f32, f32), paint: (Color, Color)) -> El {
    let (fill, border) = paint;
    let points = mask
        .points
        .iter()
        .map(|(x, y)| [*x * size.0, *y * size.1])
        .collect::<Vec<_>>();
    let shape = Shape::new().fill(points.clone(), fill).stroke_with(
        points,
        true,
        OVERLAY_BORDER_WIDTH,
        LineCap::Butt,
        border,
    );
    canvas_with(move |_, _| shape.clone()).pin(
        Some(0.0),
        Some(0.0),
        Some(0.0),
        Some(0.0),
    )
}

fn rectangle(
    mask: &MaskOverlay,
    size: (f32, f32),
    paint: (Color, Color),
) -> El {
    let (fill, border) = paint;
    let shape = el()
        .absolute(mask.left * size.0, mask.top * size.1)
        .size(mask.width * size.0, mask.height * size.1)
        .fill(fill)
        .border(OVERLAY_BORDER_WIDTH, border);
    if mask.shape == ShapeKind::Ellipse {
        shape.rounded(Rounding::Pill)
    } else {
        shape.rounded(Rounding::Mark)
    }
}

fn mask_paint(
    mask: &MaskOverlay,
    colors: Palette,
    reveal: bool,
) -> Option<(Color, Color)> {
    if reveal {
        return Some(if mask.state.is_active() {
            (alpha(colors.red, 0.30), colors.red)
        } else {
            (Color::TRANSPARENT, colors.crust)
        });
    }
    match mask.state {
        MaskState::Active => Some((colors.red, colors.red)),
        MaskState::InactiveOccluding => Some((colors.surface1, colors.crust)),
        MaskState::Inactive => None,
    }
}
