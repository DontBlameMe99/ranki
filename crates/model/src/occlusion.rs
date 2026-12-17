use std::fmt::Write as _;
use std::io;
use std::path::Path;

use crate::image_occlusion::ShapeKind;
use crate::media::{MediaKind, import};

pub const MIN_MASK_SIZE: f32 = 0.01;

const DEFAULT_STEP: f32 = 0.04;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NormalizedRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl NormalizedRect {
    #[must_use]
    pub fn from_points(start: (f32, f32), end: (f32, f32)) -> Option<Self> {
        let left = start.0.min(end.0).clamp(0.0, 1.0);
        let right = start.0.max(end.0).clamp(0.0, 1.0);
        let top = start.1.min(end.1).clamp(0.0, 1.0);
        let bottom = start.1.max(end.1).clamp(0.0, 1.0);
        let rect = Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
        };
        (rect.width >= MIN_MASK_SIZE && rect.height >= MIN_MASK_SIZE)
            .then_some(rect)
    }

    #[must_use]
    pub fn contains(&self, point: (f32, f32)) -> bool {
        point.0 >= self.left
            && point.0 <= self.left + self.width
            && point.1 >= self.top
            && point.1 <= self.top + self.height
    }
}

#[must_use]
pub fn contain_rect(
    image: (f32, f32),
    container: (f32, f32),
) -> NormalizedRect {
    if image.0 <= 0.0
        || image.1 <= 0.0
        || container.0 <= 0.0
        || container.1 <= 0.0
    {
        return NormalizedRect {
            left: 0.0,
            top: 0.0,
            width: 1.0,
            height: 1.0,
        };
    }
    let scale = (container.0 / image.0).min(container.1 / image.1);
    let width = image.0 * scale;
    let height = image.1 * scale;
    NormalizedRect {
        left: ((container.0 - width) / 2.0 / container.0).clamp(0.0, 1.0),
        top: ((container.1 - height) / 2.0 / container.1).clamp(0.0, 1.0),
        width: (width / container.0).clamp(0.0, 1.0),
        height: (height / container.1).clamp(0.0, 1.0),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OcclusionMask {
    pub shape: ShapeKind,
    pub rect: NormalizedRect,
    pub points: Vec<(f32, f32)>,
    pub text: String,
    /// A text mask's glyph height as a fraction of the image height.
    pub font_size: f32,
    /// One-based cloze ordinal; a label carries 0 and makes no card.
    pub ordinal: u32,
    /// Properties this editor does not read, kept in marker order for the next save.
    pub extra_properties: Vec<(String, String)>,
}

impl OcclusionMask {
    #[must_use]
    pub fn rect(rect: NormalizedRect, ordinal: u32) -> Self {
        Self {
            shape: ShapeKind::Rect,
            rect,
            ordinal,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn marker(&self, hides_inactive: bool) -> String {
        let mut marker = format!(
            "{{{{c{}::image-occlusion:{}:left={}:top={}",
            self.ordinal,
            self.shape.as_str(),
            ratio(self.rect.left),
            ratio(self.rect.top),
        );
        write_shape_properties(self, &mut marker);
        write_extra_properties(&self.extra_properties, &mut marker);
        if hides_inactive {
            marker.push_str(":oi=1");
        }
        marker.push_str("}}");
        marker
    }

    #[must_use]
    pub fn center(&self) -> (f32, f32) {
        (
            self.rect.left + self.rect.width / 2.0,
            self.rect.top + self.rect.height / 2.0,
        )
    }
}

fn write_shape_properties(mask: &OcclusionMask, marker: &mut String) {
    match mask.shape {
        ShapeKind::Rect => write_rect(mask, marker),
        ShapeKind::Ellipse => write_ellipse(mask, marker),
        ShapeKind::Polygon => write_polygon(mask, marker),
        ShapeKind::Text => write_text(mask, marker),
    }
}

fn write_rect(mask: &OcclusionMask, marker: &mut String) {
    let _ = write!(
        marker,
        ":width={}:height={}",
        ratio(mask.rect.width),
        ratio(mask.rect.height)
    );
}

fn write_ellipse(mask: &OcclusionMask, marker: &mut String) {
    let _ = write!(
        marker,
        ":rx={}:ry={}",
        ratio(mask.rect.width / 2.0),
        ratio(mask.rect.height / 2.0)
    );
}

fn write_polygon(mask: &OcclusionMask, marker: &mut String) {
    let points = mask
        .points
        .iter()
        .map(|(x, y)| format!("{},{}", ratio(*x), ratio(*y)))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = write!(marker, ":points={points}");
}

fn write_text(mask: &OcclusionMask, marker: &mut String) {
    let _ = write!(
        marker,
        ":text={}:scale=1:fs={}",
        escape_property(&mask.text),
        ratio(mask.font_size)
    );
}

fn write_extra_properties(
    properties: &[(String, String)],
    marker: &mut String,
) {
    for (key, value) in properties {
        if key.is_empty() {
            continue;
        }
        let _ = write!(
            marker,
            ":{}={}",
            escape_property(key),
            escape_property(value)
        );
    }
}

#[must_use]
pub fn default_mask(count: usize) -> OcclusionMask {
    let index = count % 8;
    let step = f32::from(u8::try_from(index).unwrap_or(0)) * DEFAULT_STEP;
    let rect = NormalizedRect::from_points(
        (0.2 + step, 0.2 + step),
        (0.5 + step, 0.4 + step),
    )
    .unwrap_or(NormalizedRect {
        left: 0.2,
        top: 0.2,
        width: 0.3,
        height: 0.2,
    });
    OcclusionMask {
        shape: ShapeKind::Rect,
        rect,
        ..OcclusionMask::default()
    }
}

#[must_use]
pub fn occlusion_field(
    masks: &[OcclusionMask],
    hides_inactive: bool,
) -> String {
    let mut markers = Vec::with_capacity(masks.len());
    for mask in masks {
        markers.push(mask.marker(hides_inactive));
    }
    markers.join("<br>")
}

#[must_use]
pub fn image_field(name: &str) -> String {
    let escaped = name.replace('&', "&amp;").replace('"', "&quot;");
    format!("<img src=\"{escaped}\">")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageOcclusionDraft {
    pub header: String,
    pub back_extra: String,
    pub comments: String,
    pub image: String,
    pub masks: Vec<OcclusionMask>,
    pub hides_inactive: bool,
}

impl ImageOcclusionDraft {
    #[must_use]
    pub fn into_fields(self) -> Vec<String> {
        vec![
            occlusion_field(&self.masks, self.hides_inactive),
            image_field(&self.image),
            self.header,
            self.back_extra,
            self.comments,
        ]
    }
}

pub const IMAGE_EXTENSIONS: [&str; 8] =
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif"];

#[must_use]
pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

pub fn import_image(source: &Path, media_dir: &Path) -> io::Result<String> {
    import(source, media_dir, MediaKind::Image)
}

#[must_use]
pub fn ratio(value: f32) -> String {
    let rounded = (value.clamp(0.0, 1.0) * 10_000.0).round() / 10_000.0;
    let text = format!("{rounded:.4}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        String::from("0")
    } else {
        trimmed.to_owned()
    }
}

#[must_use]
pub fn parse_ratio(text: &str) -> Option<f32> {
    let trimmed = text.trim();
    let (digits, percent) = trimmed
        .strip_suffix('%')
        .map_or((trimmed, false), |digits| (digits, true));
    let value: f32 = digits.trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let ratio = if percent || value > 1.0 {
        value / 100.0
    } else {
        value
    };
    Some(ratio.clamp(0.0, 1.0))
}

#[must_use]
pub fn parse_scale(text: &str) -> Option<f32> {
    let value: f32 = text.trim().parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

fn escape_property(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('=', "\\=")
}

#[must_use]
pub fn label_rect(
    corner: (f32, f32),
    text: &str,
    font_size: f32,
) -> NormalizedRect {
    let glyphs =
        f32::from(u16::try_from(text.chars().count()).unwrap_or(u16::MAX));
    NormalizedRect {
        left: corner.0,
        top: corner.1,
        width: (font_size * 0.55 * glyphs.max(1.0)).min(1.0 - corner.0),
        height: font_size.min(1.0 - corner.1),
    }
}

#[must_use]
pub fn outline_bounds(points: &[(f32, f32)]) -> Option<NormalizedRect> {
    let first = points.first()?;
    let mut left = first.0;
    let mut right = first.0;
    let mut top = first.1;
    let mut bottom = first.1;
    for (x, y) in points {
        left = left.min(*x);
        right = right.max(*x);
        top = top.min(*y);
        bottom = bottom.max(*y);
    }
    Some(NormalizedRect {
        left,
        top,
        width: right - left,
        height: bottom - top,
    })
}

#[cfg(test)]
mod tests {
    use super::{NormalizedRect, OcclusionMask, parse_ratio};
    use crate::image_occlusion::ShapeKind;
    use crate::parse_image_occlusion_field;

    #[expect(
        clippy::too_many_arguments,
        reason = "the four coordinates read like the marker grammar"
    )]
    fn rect(left: f32, top: f32, width: f32, height: f32) -> NormalizedRect {
        NormalizedRect {
            left,
            top,
            width,
            height,
        }
    }

    #[test]
    fn rect_marker_round_trips_through_the_parser() {
        let mask = OcclusionMask::rect(rect(0.25, 0.125, 0.5, 0.25), 1);
        let marker = mask.marker(false);
        assert_eq!(
            marker,
            "{{c1::image-occlusion:rect:left=0.25:top=0.125:width=0.5:height=0.25}}"
        );
        let field = parse_image_occlusion_field(&marker);
        assert_eq!(field.shapes.len(), 1);
        assert_eq!(field.shapes[0].shape, ShapeKind::Rect);
        assert_eq!(field.shapes[0].ordinals, [1]);
        for (key, value) in [
            ("left", "0.25"),
            ("top", "0.125"),
            ("width", "0.5"),
            ("height", "0.25"),
        ] {
            assert_eq!(
                field.shapes[0].properties.get(key).map(String::as_str),
                Some(value)
            );
        }
        assert_eq!(parse_ratio(".2325"), Some(0.2325));
        assert_eq!(parse_ratio("0.5"), Some(0.5));
        assert_eq!(parse_ratio("25%"), Some(0.25));
        assert_eq!(parse_ratio("25"), Some(0.25), "old notes hold percentages");
        assert_eq!(parse_ratio(""), None);
        assert_eq!(parse_ratio("wide"), None);
    }

    #[test]
    fn label_markers_hold_escaped_text_and_make_no_card() {
        let mask = OcclusionMask {
            shape: ShapeKind::Text,
            rect: rect(0.2, 0.3, 0.2, 0.05),
            text: "a:b \\ c".to_owned(),
            font_size: 0.05,
            ordinal: 0,
            ..OcclusionMask::default()
        };
        let marker = mask.marker(false);
        assert_eq!(
            marker,
            r"{{c0::image-occlusion:text:left=0.2:top=0.3:text=a\:b \\ c:scale=1:fs=0.05}}"
        );
        let parsed = parse_image_occlusion_field(&marker);
        assert_eq!(parsed.shapes[0].ordinals, [0]);
        assert_eq!(
            parsed.shapes[0].properties.get("text").map(String::as_str),
            Some("a:b \\ c")
        );
        let mut mask = OcclusionMask::rect(rect(0.25, 0.125, 0.5, 0.25), 1);
        mask.extra_properties =
            vec![("futureKey".to_owned(), "future:value".to_owned())];
        let marker = mask.marker(false);
        assert!(marker.contains(":futureKey=future\\:value"), "{marker}");
        let parsed = parse_image_occlusion_field(&marker);
        assert_eq!(
            parsed.shapes[0]
                .properties
                .get("futureKey")
                .map(String::as_str),
            Some("future:value")
        );
    }
}
