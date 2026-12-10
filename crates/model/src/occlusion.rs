//! Authoring helpers for built-in image-occlusion notes.
//!
//! Masks live in image-relative coordinates, so the same numbers are written to
//! Anki's `Occlusion` field and drawn by the add-card editor.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use crate::media::import;

/// Smallest normalized side a drawn mask may have.
pub const MIN_MASK_SIZE: f32 = 0.01;

/// Pattern offset so repeated masks do not stack on the same spot.
const DEFAULT_STEP: f32 = 0.04;

/// Shape kinds Anki stores in an `Occlusion` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskShape {
    Rect,
    Ellipse,
    Polygon,
    Text,
}

impl MaskShape {
    /// Shape name used in Anki's `image-occlusion:` marker.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Polygon => "polygon",
            Self::Text => "text",
        }
    }

    /// True for a label, which is drawn on both card sides and hides nothing.
    ///
    /// Anki writes a label as `c0`, so it never makes a card.
    #[must_use]
    pub const fn is_label(self) -> bool {
        matches!(self, Self::Text)
    }
}

/// Mask geometry, relative to the image: all values are `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizedRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl NormalizedRect {
    /// Clamps the corners into the image and rejects accidental clicks.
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

    /// True when an image-relative point falls inside the mask.
    #[must_use]
    pub fn contains(&self, point: (f32, f32)) -> bool {
        point.0 >= self.left
            && point.0 <= self.left + self.width
            && point.1 >= self.top
            && point.1 <= self.top + self.height
    }
}

/// Rectangle an image occupies when contained inside a larger box.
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

/// One drawn occlusion shape.
#[derive(Clone, Debug, PartialEq)]
pub struct OcclusionMask {
    pub shape: MaskShape,
    /// Bounding box in image-relative coordinates. For a label it holds the
    /// corner it is drawn from and the box its text covers.
    pub rect: NormalizedRect,
    /// Closed outline in image-relative coordinates; polygon masks only.
    pub points: Vec<(f32, f32)>,
    /// Text drawn on the image; text masks only.
    pub text: String,
    /// Height of a text mask's glyphs as a fraction of the image height.
    pub font_size: f32,
    /// One-based cloze ordinal. A label carries `0` and makes no card.
    pub ordinal: u32,
}

impl Default for OcclusionMask {
    fn default() -> Self {
        Self {
            shape: MaskShape::Rect,
            rect: NormalizedRect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            },
            points: Vec::new(),
            text: String::new(),
            font_size: 0.0,
            ordinal: 0,
        }
    }
}

impl OcclusionMask {
    /// A rectangle mask hiding `ordinal`.
    #[must_use]
    pub fn rect(rect: NormalizedRect, ordinal: u32) -> Self {
        Self {
            shape: MaskShape::Rect,
            rect,
            ordinal,
            ..Self::default()
        }
    }

    /// Anki's marker for this shape.
    #[must_use]
    pub fn marker(&self, hides_inactive: bool) -> String {
        let mut marker = format!(
            "{{{{c{}::image-occlusion:{}:left={}:top={}",
            self.ordinal,
            self.shape.as_str(),
            ratio(self.rect.left),
            ratio(self.rect.top),
        );
        match self.shape {
            MaskShape::Rect => {
                let _ = write!(
                    marker,
                    ":width={}:height={}",
                    ratio(self.rect.width),
                    ratio(self.rect.height)
                );
            }
            MaskShape::Ellipse => {
                let _ = write!(
                    marker,
                    ":rx={}:ry={}",
                    ratio(self.rect.width / 2.0),
                    ratio(self.rect.height / 2.0)
                );
            }
            MaskShape::Polygon => {
                let points = self
                    .points
                    .iter()
                    .map(|(x, y)| format!("{},{}", ratio(*x), ratio(*y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = write!(marker, ":points={points}");
            }
            MaskShape::Text => {
                let _ = write!(
                    marker,
                    ":text={}:scale=1:fs={}",
                    escape_property(&self.text),
                    ratio(self.font_size)
                );
            }
        }
        if hides_inactive {
            marker.push_str(":oi=1");
        }
        marker.push_str("}}");
        marker
    }

    /// Mask center, for placing the cloze label.
    #[must_use]
    pub fn center(&self) -> (f32, f32) {
        (
            self.rect.left + self.rect.width / 2.0,
            self.rect.top + self.rect.height / 2.0,
        )
    }
}

/// A staggered rectangle mask for occlusion fixtures.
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
        shape: MaskShape::Rect,
        rect,
        ..OcclusionMask::default()
    }
}

/// Anki's `Occlusion` field: one marker per mask, joined by `<br>`.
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

/// Anki's `Image` field value.
#[must_use]
pub fn image_field(name: &str) -> String {
    let escaped = name.replace('&', "&amp;").replace('"', "&quot;");
    format!("<img src=\"{escaped}\">")
}

/// Field values in the stock Image Occlusion model order.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the five stock fields belong together"
)]
pub fn image_occlusion_fields(
    header: &str,
    back_extra: &str,
    comments: &str,
    image: &str,
    masks: &[OcclusionMask],
    hides_inactive: bool,
) -> Vec<String> {
    vec![
        occlusion_field(masks, hides_inactive),
        image_field(image),
        header.to_owned(),
        back_extra.to_owned(),
        comments.to_owned(),
    ]
}

/// Extensions accepted for uploaded occlusion images.
pub const IMAGE_EXTENSIONS: [&str; 8] =
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif"];

/// True for file names the editor treats as images.
#[must_use]
pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

/// Image files in `dir`, sorted by name. A missing directory lists nothing.
#[must_use]
pub fn media_images(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && is_image_name(&entry.file_name().to_string_lossy())
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Copies `source` into the collection media directory and returns its file
/// name. An existing name gets a numeric suffix so uploads never overwrite media.
///
/// # Errors
///
/// Returns an error for a missing, unsupported, or unsafe file name, or when
/// the copy into `media_dir` fails.
pub fn import_image(source: &Path, media_dir: &Path) -> io::Result<String> {
    import(source, media_dir, &IMAGE_EXTENSIONS, "choose an image file")
}

/// Converts a window position into image-relative coordinates.
#[must_use]
pub fn relative_position(
    position: (f32, f32),
    origin: (f32, f32),
    size: (f32, f32),
) -> (f32, f32) {
    let ratio = |value: f32, start: f32, length: f32| {
        if length <= 0.0 {
            0.0
        } else {
            (value - start) / length
        }
    };
    (
        ratio(position.0, origin.0, size.0).clamp(0.0, 1.0),
        ratio(position.1, origin.1, size.1).clamp(0.0, 1.0),
    )
}

/// Formats a normalized coordinate the way Anki writes it in markers.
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

/// Reads a normalized coordinate the way markers store it.
///
/// Old notes hold percentages instead of fractions, so a number above one is
/// divided by a hundred, as Anki's own reader does.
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

/// Reads a text label's resize factor. It is a multiplier, not a coordinate.
#[must_use]
pub fn parse_scale(text: &str) -> Option<f32> {
    let value: f32 = text.trim().parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// Escapes a property value the way Anki writes it in a marker.
fn escape_property(text: &str) -> String {
    text.replace('\\', "\\\\").replace(':', "\\:")
}

/// Box a text label covers, from the corner it is drawn at.
///
/// Anki keeps only a label's corner and font size, so its box is estimated
/// from the default font's average glyph width.
#[must_use]
pub fn label_rect(
    corner: (f32, f32),
    text: &str,
    font_size: f32,
) -> NormalizedRect {
    #[expect(
        clippy::cast_precision_loss,
        reason = "labels are short, so their character count stays exact"
    )]
    let glyphs = text.chars().count() as f32;
    NormalizedRect {
        left: corner.0,
        top: corner.1,
        width: (font_size * 0.55 * glyphs.max(1.0)).min(1.0 - corner.0),
        height: font_size.min(1.0 - corner.1),
    }
}

/// Box around an outline, or `None` when it has no points.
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
    use super::{
        MaskShape, NormalizedRect, OcclusionMask, contain_rect, default_mask,
        image_field, image_occlusion_fields, import_image, is_image_name,
        label_rect, occlusion_field, outline_bounds, parse_ratio, parse_scale,
        ratio, relative_position,
    };
    use crate::image_occlusion::ShapeKind;
    use crate::parse_image_occlusion_field;
    use std::fs;
    use std::path::PathBuf;
    use std::process;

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
    }

    #[test]
    fn ellipse_markers_carry_radii_the_way_anki_draws_them() {
        let mask = OcclusionMask {
            shape: MaskShape::Ellipse,
            rect: rect(0.1, 0.2, 0.3, 0.4),
            ordinal: 1,
            ..OcclusionMask::default()
        };
        let marker = mask.marker(false);
        assert_eq!(
            marker,
            "{{c1::image-occlusion:ellipse:left=0.1:top=0.2:rx=0.15:ry=0.2}}"
        );
        let parsed = parse_image_occlusion_field(&marker);
        assert_eq!(
            parsed.shapes[0].properties.get("rx").map(String::as_str),
            Some("0.15")
        );
    }

    #[test]
    fn field_markers_keep_their_own_ordinals_and_hide_flag() {
        let masks = [
            OcclusionMask {
                shape: MaskShape::Ellipse,
                rect: rect(0.1, 0.2, 0.3, 0.4),
                ordinal: 1,
                ..OcclusionMask::default()
            },
            OcclusionMask::rect(rect(0.5, 0.5, 0.2, 0.1), 3),
        ];
        let field = occlusion_field(&masks, true);
        let parsed = parse_image_occlusion_field(&field);
        assert_eq!(parsed.shapes.len(), 2);
        assert_eq!(parsed.shapes[0].ordinals, [1]);
        assert_eq!(parsed.shapes[1].ordinals, [3], "ordinals are preserved");
        assert_eq!(parsed.shapes[0].shape, ShapeKind::Ellipse);
        assert!(field.contains("<br>{{c3::image-occlusion:rect:"));
        assert_eq!(
            parsed.shapes[1].properties.get("oi").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn polygon_markers_round_trip_their_outline() {
        let mask = OcclusionMask {
            shape: MaskShape::Polygon,
            points: vec![(0.1, 0.2), (0.5, 0.2), (0.3, 0.6)],
            ordinal: 2,
            ..OcclusionMask::default()
        };
        let marker = mask.marker(false);
        assert_eq!(
            marker,
            "{{c2::image-occlusion:polygon:left=0:top=0:points=0.1,0.2 0.5,0.2 0.3,0.6}}"
        );
        let parsed = parse_image_occlusion_field(&marker);
        assert_eq!(parsed.shapes[0].shape, ShapeKind::Polygon);
        assert_eq!(
            parsed.shapes[0]
                .properties
                .get("points")
                .map(String::as_str),
            Some("0.1,0.2 0.5,0.2 0.3,0.6")
        );
    }

    #[test]
    fn label_markers_hold_escaped_text_and_make_no_card() {
        let mask = OcclusionMask {
            shape: MaskShape::Text,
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
    }

    #[test]
    fn drag_points_normalize_whatever_direction_they_came_from() {
        let dragged =
            NormalizedRect::from_points((0.7, 0.6), (0.2, 0.1)).expect("drag");
        assert_eq!(dragged, rect(0.2, 0.1, 0.5, 0.5));
        let clamped = NormalizedRect::from_points((-0.2, 0.5), (1.4, 0.9))
            .expect("clamped drag");
        assert!((clamped.left - 0.0).abs() < f32::EPSILON);
        assert!((clamped.top - 0.5).abs() < f32::EPSILON);
        assert!((clamped.width - 1.0).abs() < f32::EPSILON);
        assert!((clamped.height - 0.4).abs() < 1e-5, "{clamped:?}");
    }

    #[test]
    fn clicks_and_slivers_do_not_create_masks() {
        assert_eq!(NormalizedRect::from_points((0.5, 0.5), (0.5, 0.5)), None);
        assert_eq!(NormalizedRect::from_points((0.5, 0.5), (0.505, 0.9)), None);
    }

    #[test]
    fn mask_bounds_include_their_edges() {
        let box_ = rect(0.2, 0.3, 0.4, 0.5);
        assert!(box_.contains((0.2, 0.3)));
        assert!(box_.contains((0.6, 0.8)));
        assert!(!box_.contains((0.19, 0.5)));
        assert!(!box_.contains((0.4, 0.81)));
    }

    #[test]
    fn outlines_are_measured_from_their_points() {
        let bounds =
            outline_bounds(&[(0.3, 0.1), (0.5, 0.4), (0.2, 0.6)]).expect("box");
        assert_eq!(bounds, rect(0.2, 0.1, 0.3, 0.5));
        assert_eq!(outline_bounds(&[]), None);
    }

    #[test]
    fn label_boxes_follow_their_text_and_font_size() {
        let short = label_rect((0.1, 0.2), "A", 0.05);
        let long = label_rect((0.1, 0.2), "A longer label", 0.05);
        assert!(long.width > short.width);
        assert_eq!(short.height, 0.05);
    }

    #[test]
    fn field_values_follow_the_stock_model_order() {
        let masks = [OcclusionMask::rect(rect(0.1, 0.1, 0.2, 0.2), 1)];
        let fields =
            image_occlusion_fields("H", "B", "C", "pic.png", &masks, true);
        assert_eq!(fields.len(), 5);
        assert!(fields[0].starts_with("{{c1::image-occlusion:rect:"));
        assert!(fields[0].ends_with(":oi=1}}"));
        assert_eq!(fields[1], "<img src=\"pic.png\">");
        assert_eq!(&fields[2..], ["H", "B", "C"]);
        assert_eq!(image_field("a.png"), "<img src=\"a.png\">");
        assert_eq!(image_field("a\"b.png"), "<img src=\"a&quot;b.png\">");
        assert_eq!(image_field("a&b.png"), "<img src=\"a&amp;b.png\">");
    }

    #[test]
    fn default_masks_stagger_so_repeats_stay_visible() {
        let first = default_mask(0);
        let second = default_mask(1);
        assert_ne!(first.rect.left, second.rect.left);
        assert!(second.rect.left > first.rect.left);
        assert!(default_mask(0).rect.width >= super::MIN_MASK_SIZE);
    }

    #[test]
    fn pointer_positions_become_image_ratios() {
        assert_eq!(
            relative_position((150.0, 60.0), (100.0, 10.0), (200.0, 100.0)),
            (0.25, 0.5)
        );
        assert_eq!(
            relative_position((10.0, 10.0), (100.0, 10.0), (0.0, 0.0)),
            (0.0, 0.0)
        );
        assert_eq!(
            relative_position((400.0, -40.0), (100.0, 10.0), (200.0, 100.0)),
            (1.0, 0.0)
        );
    }

    #[test]
    fn contained_images_keep_their_aspect_ratio_and_center() {
        let rect = contain_rect((200.0, 100.0), (400.0, 400.0));
        assert_eq!(
            rect,
            NormalizedRect {
                left: 0.0,
                top: 0.25,
                width: 1.0,
                height: 0.5,
            }
        );
        let portrait = contain_rect((100.0, 200.0), (400.0, 400.0));
        assert_eq!((portrait.left, portrait.width), (0.25, 0.5));
    }

    #[test]
    fn ratios_are_trimmed_to_four_places() {
        assert_eq!(ratio(0.123_456), "0.1235");
        assert_eq!(ratio(0.5), "0.5");
        assert_eq!(ratio(0.0), "0");
        assert_eq!(ratio(1.0), "1");
    }

    #[test]
    fn label_scales_read_as_plain_multipliers() {
        assert_eq!(parse_scale("1.5"), Some(1.5));
        assert_eq!(parse_scale(".5"), Some(0.5));
        assert_eq!(parse_scale("0"), None);
        assert_eq!(parse_scale("-1"), None);
        assert_eq!(parse_scale(""), None);
    }

    #[test]
    fn stored_ratios_read_fractions_and_percentages() {
        assert_eq!(parse_ratio(".2325"), Some(0.2325));
        assert_eq!(parse_ratio("0.5"), Some(0.5));
        assert_eq!(parse_ratio("25%"), Some(0.25));
        assert_eq!(parse_ratio("25"), Some(0.25), "old notes hold percentages");
        assert_eq!(parse_ratio(""), None);
        assert_eq!(parse_ratio("wide"), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(".tmp")
            .join(format!("occlusion-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch directory");
        dir
    }

    #[test]
    fn image_names_only_match_known_extensions() {
        assert!(is_image_name("diagram.PNG"));
        assert!(!is_image_name("audio.mp3"));
        assert!(!is_image_name("no-extension"));
    }

    #[test]
    fn uploaded_images_keep_existing_media_and_reject_other_files() {
        let root = scratch("upload");
        let source_dir = root.join("source");
        let media_dir = root.join("media");
        fs::create_dir_all(&source_dir).expect("source directory");
        fs::create_dir_all(&media_dir).expect("media directory");
        let source = source_dir.join("diagram.png");
        fs::write(&source, b"new").expect("source image");
        fs::write(media_dir.join("diagram.png"), b"old").expect("old image");

        let stored = import_image(&source, &media_dir).expect("copy image");
        assert_eq!(stored, "diagram-2.png");
        assert_eq!(fs::read(media_dir.join(&stored)).unwrap(), b"new");
        assert_eq!(fs::read(media_dir.join("diagram.png")).unwrap(), b"old");

        let text = source_dir.join("notes.txt");
        fs::write(&text, b"not an image").expect("text file");
        assert!(import_image(&text, &media_dir).is_err());
        let unsafe_name = source_dir.join("bad\"name.png");
        fs::write(&unsafe_name, b"image").expect("unsafe name");
        assert!(import_image(&unsafe_name, &media_dir).is_err());

        fs::remove_dir_all(&root).expect("cleanup");
    }
}
