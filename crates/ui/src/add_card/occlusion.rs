//! Image occlusion: mask geometry, the drawing state, and image upload.

use ranki_model::{
    image_occlusion::{ShapeKind, ShapeMask},
    occlusion::{
        IMAGE_EXTENSIONS, MaskShape, NormalizedRect, OcclusionMask,
        contain_rect, default_mask, import_image, label_rect, outline_bounds,
        parse_ratio, parse_scale,
    },
    parse_image_occlusion_field,
};
use rune::{FileDialogOptions, PointerButton, TextEdit, Tx};

use crate::app::{State as AppState, ToastKind};
use crate::card_view::{MediaKind, media_refs};

const MIN_MASK_SIZE: f32 = 0.01;

/// How the masks that are not being guessed look on the question side.
///
/// Anki's `oi=1` marker is its "hide all, guess one" mode: every other mask is
/// covered too, so the picture shows no answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum OcclusionMode {
    #[default]
    HideAllGuessOne,
    HideOneGuessOne,
}

impl OcclusionMode {
    pub(super) fn hides_all(self) -> bool {
        self == Self::HideAllGuessOne
    }
}

/// The selected mask when a gesture starts, so a drag works from one snapshot.
#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    rect: NormalizedRect,
    points: Vec<(f32, f32)>,
    font_size: f32,
}

impl Snapshot {
    fn of(mask: &OcclusionMask) -> Self {
        Self {
            rect: mask.rect,
            points: mask.points.clone(),
            font_size: mask.font_size,
        }
    }
}

/// One held pointer gesture in the occlusion canvas.
#[derive(Clone, Debug)]
pub(super) enum DragState {
    Draw {
        start: (f32, f32),
        end: (f32, f32),
    },
    Move {
        index: usize,
        start: (f32, f32),
        snapshot: Snapshot,
    },
    Resize {
        index: usize,
        anchor: (f32, f32),
        moves_right: bool,
        moves_down: bool,
        snapshot: Snapshot,
        moved: bool,
    },
}

/// Image occlusion authoring state, all geometry relative to the image.
#[derive(Default)]
pub(super) struct Occlusion {
    pub(super) image: Option<String>,
    pub(super) masks: Vec<OcclusionMask>,
    pub(super) selected: Option<usize>,
    pub(super) mode: OcclusionMode,
    pub(super) drag: Option<DragState>,
    pub(super) canvas: (f32, f32),
    /// Text of the selected label, typed in the side panel.
    pub(super) label: TextEdit,
}

#[expect(
    clippy::excessive_nesting,
    clippy::wildcard_enum_match_arm,
    clippy::too_many_arguments,
    reason = "pointer geometry uses the old occlusion algorithm"
)]
impl Occlusion {
    /// Where the picture sits inside the canvas, from its pixel size.
    pub(super) fn image_rect(
        &self,
        size: Option<(f32, f32)>,
    ) -> NormalizedRect {
        match size {
            Some(picture) if self.canvas.0 > 0.0 && self.canvas.1 > 0.0 => {
                contain_rect(picture, self.canvas)
            }
            _ => NormalizedRect {
                left: 0.0,
                top: 0.0,
                width: 1.0,
                height: 1.0,
            },
        }
    }

    fn point(
        &self,
        local: (f32, f32),
        canvas: (f32, f32),
        size: Option<(f32, f32)>,
    ) -> Option<(f32, f32)> {
        if canvas.0 <= 0.0 || canvas.1 <= 0.0 {
            return None;
        }
        let rect = self.image_rect(size);
        let width = rect.width * canvas.0;
        let height = rect.height * canvas.1;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let x = (local.0 - rect.left * canvas.0) / width;
        let y = (local.1 - rect.top * canvas.1) / height;
        Some((x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)))
    }

    fn mask_at(&self, point: (f32, f32)) -> Option<usize> {
        self.masks
            .iter()
            .enumerate()
            .rev()
            .find(|(_, mask)| mask.rect.contains(point))
            .map(|(index, _)| index)
    }

    pub(super) fn press(
        &mut self,
        local: (f32, f32),
        canvas: (f32, f32),
        size: Option<(f32, f32)>,
        button: PointerButton,
    ) -> bool {
        if self.image.is_none() {
            return false;
        }
        let Some(point) = self.point(local, canvas, size) else {
            return false;
        };
        let hit = self.mask_at(point);
        if hit.is_some() || matches!(button, PointerButton::Primary) {
            self.selected = hit;
            self.sync_label();
        }
        self.drag = match button {
            PointerButton::Primary => Some(if let Some(index) = hit {
                let snapshot = self.masks.get(index).map_or_else(
                    || Snapshot {
                        rect: NormalizedRect {
                            left: 0.0,
                            top: 0.0,
                            width: 0.0,
                            height: 0.0,
                        },
                        points: Vec::new(),
                        font_size: 0.0,
                    },
                    Snapshot::of,
                );
                DragState::Move {
                    index,
                    start: point,
                    snapshot,
                }
            } else {
                DragState::Draw {
                    start: point,
                    end: point,
                }
            }),
            PointerButton::Secondary => hit.and_then(|index| {
                let mask = self.masks.get(index)?;
                let snapshot = Snapshot::of(mask);
                let rect = mask.rect;
                let right = point.0 >= rect.left + rect.width / 2.0;
                let down = point.1 >= rect.top + rect.height / 2.0;
                Some(DragState::Resize {
                    index,
                    anchor: (
                        if right {
                            rect.left
                        } else {
                            rect.left + rect.width
                        },
                        if down {
                            rect.top
                        } else {
                            rect.top + rect.height
                        },
                    ),
                    moves_right: right,
                    moves_down: down,
                    snapshot,
                    moved: false,
                })
            }),
            _ => None,
        };
        self.drag.is_some()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one gesture keeps move and resize next to the draw case"
    )]
    pub(super) fn drag_to(
        &mut self,
        local: (f32, f32),
        canvas: (f32, f32),
        size: Option<(f32, f32)>,
    ) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let Some(point) = self.point(local, canvas, size) else {
            self.drag = Some(drag);
            return false;
        };
        self.drag = Some(match drag {
            DragState::Draw { start, .. } => {
                DragState::Draw { start, end: point }
            }
            DragState::Move {
                index,
                start,
                snapshot,
            } => {
                if let Some(mask) = self.masks.get_mut(index) {
                    let left_allowed = 1.0 - snapshot.rect.width;
                    let top_allowed = 1.0 - snapshot.rect.height;
                    let left = (snapshot.rect.left + point.0 - start.0)
                        .clamp(0.0, left_allowed.max(0.0));
                    let top = (snapshot.rect.top + point.1 - start.1)
                        .clamp(0.0, top_allowed.max(0.0));
                    let dx = left - snapshot.rect.left;
                    let dy = top - snapshot.rect.top;
                    mask.rect.left = left;
                    mask.rect.top = top;
                    if mask.shape == MaskShape::Polygon {
                        mask.points = snapshot
                            .points
                            .iter()
                            .map(|(x, y)| (x + dx, y + dy))
                            .collect();
                    }
                }
                DragState::Move {
                    index,
                    start,
                    snapshot,
                }
            }
            DragState::Resize {
                index,
                anchor,
                moves_right,
                moves_down,
                snapshot,
                moved,
            } => {
                let width = (if moves_right {
                    point.0 - anchor.0
                } else {
                    anchor.0 - point.0
                })
                .max(MIN_MASK_SIZE);
                let height = (if moves_down {
                    point.1 - anchor.1
                } else {
                    anchor.1 - point.1
                })
                .max(MIN_MASK_SIZE);
                let rect = NormalizedRect {
                    left: (if moves_right {
                        anchor.0
                    } else {
                        anchor.0 - width
                    })
                    .clamp(0.0, 1.0 - width),
                    top: (if moves_down {
                        anchor.1
                    } else {
                        anchor.1 - height
                    })
                    .clamp(0.0, 1.0 - height),
                    width,
                    height,
                };
                if moved && let Some(mask) = self.masks.get_mut(index) {
                    resize(mask, &snapshot, rect);
                }
                DragState::Resize {
                    index,
                    anchor,
                    moves_right,
                    moves_down,
                    snapshot,
                    moved: true,
                }
            }
        });
        true
    }

    pub(super) fn finish(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        match drag {
            DragState::Draw { start, end } => {
                if let Some(rect) = NormalizedRect::from_points(start, end) {
                    let ordinal = self.next_ordinal(None);
                    self.masks.push(OcclusionMask::rect(rect, ordinal));
                    self.selected = self.masks.len().checked_sub(1);
                    self.sync_label();
                    true
                } else {
                    false
                }
            }
            DragState::Resize {
                index,
                moved: false,
                ..
            } => {
                if index < self.masks.len() {
                    self.remove_mask(index);
                    true
                } else {
                    false
                }
            }
            DragState::Move { .. } | DragState::Resize { .. } => false,
        }
    }

    pub(super) fn drag_rect(&self) -> Option<NormalizedRect> {
        match self.drag.as_ref()? {
            DragState::Draw { start, end } => {
                NormalizedRect::from_points(*start, *end)
            }
            _ => None,
        }
    }

    /// Ordinal a new mask takes: the smallest one no other mask hides.
    fn next_ordinal(&self, skip: Option<usize>) -> u32 {
        let mut ordinal = 1;
        loop {
            let taken = self.masks.iter().enumerate().any(|(index, mask)| {
                Some(index) != skip && mask.ordinal == ordinal
            });
            if !taken {
                return ordinal;
            }
            ordinal = ordinal.saturating_add(1);
        }
    }

    pub(super) fn add_mask(&mut self) {
        if self.image.is_none() {
            return;
        }
        let ordinal = self.next_ordinal(None);
        let mut mask = default_mask(self.masks.len());
        mask.ordinal = ordinal;
        self.masks.push(mask);
        self.selected = self.masks.len().checked_sub(1);
        self.sync_label();
    }

    pub(super) fn remove_mask(&mut self, index: usize) {
        if index >= self.masks.len() {
            return;
        }
        self.masks.remove(index);
        self.selected = match self.selected {
            Some(selected) if selected == index => None,
            Some(selected) if selected > index => selected.checked_sub(1),
            other => other,
        };
        self.sync_label();
    }

    /// Turns the selected mask into `shape`, keeping the room it covers.
    pub(super) fn set_shape(&mut self, shape: MaskShape) {
        let Some(index) = self.selected else {
            return;
        };
        if self.masks.get(index).is_none_or(|mask| mask.shape == shape) {
            return;
        }
        // An A to B shape change keeps the card the mask already hides. Only a
        // label, which hides nothing, needs a fresh ordinal.
        let current = self.masks.get(index).map_or(0, |mask| mask.ordinal);
        let ordinal = if shape.is_label() {
            0
        } else if current == 0 {
            self.next_ordinal(Some(index))
        } else {
            current
        };
        let Some(mask) = self.masks.get_mut(index) else {
            return;
        };
        match shape {
            MaskShape::Polygon => {
                mask.points = rect_outline(mask.rect);
            }
            MaskShape::Text => {
                if mask.text.is_empty() {
                    mask.text = String::from("Label");
                }
                mask.font_size = mask.rect.height.max(MIN_MASK_SIZE);
                mask.rect = label_rect(
                    (mask.rect.left, mask.rect.top),
                    &mask.text,
                    mask.font_size,
                );
            }
            MaskShape::Rect | MaskShape::Ellipse => {}
        }
        mask.shape = shape;
        mask.ordinal = ordinal;
        self.sync_label();
        if shape.is_label() {
            self.label.focused = true;
        }
    }

    /// Reloads the label field from the selected mask.
    pub(super) fn sync_label(&mut self) {
        let text = self
            .selected
            .and_then(|index| self.masks.get(index))
            .filter(|mask| mask.shape.is_label())
            .map(|mask| mask.text.clone())
            .unwrap_or_default();
        self.label.replace_text(text);
        self.label.set_caret(self.label.text.len());
    }

    /// Writes the typed label back into the selected mask.
    pub(super) fn label_changed(&mut self) {
        let text = self.label.text.clone();
        let Some(mask) =
            self.selected.and_then(|index| self.masks.get_mut(index))
        else {
            return;
        };
        if !mask.shape.is_label() {
            return;
        }
        mask.text = text;
        mask.rect = label_rect(
            (mask.rect.left, mask.rect.top),
            &mask.text,
            mask.font_size,
        );
    }

    /// Seeds the canvas from a stored note's `Occlusion` and `Image` fields.
    pub(super) fn load(&mut self, occlusion: &str, image: &str) {
        self.clear();
        self.image = media_refs(image)
            .into_iter()
            .find(|media| media.kind == MediaKind::Image)
            .map(|media| media.name);
        // A stored note only carries the flag when it hides every mask.
        self.mode = OcclusionMode::HideOneGuessOne;
        for shape in parse_image_occlusion_field(occlusion).shapes {
            let mask = mask_from_shape(&shape);
            if shape.properties.get("oi").is_some_and(|value| value == "1") {
                self.mode = OcclusionMode::HideAllGuessOne;
            }
            self.masks.push(mask);
        }
        self.sync_label();
    }

    pub(super) fn clear(&mut self) {
        self.image = None;
        self.masks.clear();
        self.selected = None;
        self.mode = OcclusionMode::default();
        self.drag = None;
        self.label.replace_text(String::new());
    }
}

/// The four corners of a box, clockwise, as a polygon outline.
fn rect_outline(rect: NormalizedRect) -> Vec<(f32, f32)> {
    vec![
        (rect.left, rect.top),
        (rect.left + rect.width, rect.top),
        (rect.left + rect.width, rect.top + rect.height),
        (rect.left, rect.top + rect.height),
    ]
}

/// Moves an outline from one box into another, point by point.
fn remap_points(
    points: &[(f32, f32)],
    from: NormalizedRect,
    to: NormalizedRect,
) -> Vec<(f32, f32)> {
    points
        .iter()
        .map(|(x, y)| {
            (
                to.left + (x - from.left) / from.width * to.width,
                to.top + (y - from.top) / from.height * to.height,
            )
        })
        .collect()
}

/// Resizes a mask from the room it covered when the gesture started.
fn resize(mask: &mut OcclusionMask, before: &Snapshot, rect: NormalizedRect) {
    match mask.shape {
        MaskShape::Polygon => {
            if before.rect.width > 0.0 && before.rect.height > 0.0 {
                mask.points = remap_points(&before.points, before.rect, rect);
            }
            mask.rect = rect;
        }
        MaskShape::Text => {
            let scale = if before.rect.height > 0.0 {
                rect.height / before.rect.height
            } else {
                1.0
            };
            mask.font_size =
                (before.font_size * scale).clamp(MIN_MASK_SIZE, 1.0);
            mask.rect =
                label_rect((rect.left, rect.top), &mask.text, mask.font_size);
        }
        MaskShape::Rect | MaskShape::Ellipse => mask.rect = rect,
    }
}

/// Seeds the canvas from a stored note's fields.
pub(super) fn load(state: &mut AppState, fields: &[String]) {
    let field = fields.first().map_or("", String::as_str);
    let image = fields.get(1).map_or("", String::as_str);
    state.add.occlusion.load(field, image);
}

/// Maps one parsed marker onto the mask the canvas edits.
fn mask_from_shape(shape: &ShapeMask) -> OcclusionMask {
    let ratio = |key: &str, fallback: f32| {
        shape
            .properties
            .get(key)
            .and_then(|value| parse_ratio(value))
            .unwrap_or(fallback)
    };
    let ordinal = shape
        .ordinals
        .iter()
        .copied()
        .find(|ordinal| *ordinal != 0)
        .unwrap_or(0);
    let left = ratio("left", 0.0);
    let top = ratio("top", 0.0);
    let mut mask = OcclusionMask {
        shape: match shape.shape {
            ShapeKind::Rect => MaskShape::Rect,
            ShapeKind::Ellipse => MaskShape::Ellipse,
            ShapeKind::Polygon => MaskShape::Polygon,
            ShapeKind::Text => MaskShape::Text,
        },
        ordinal,
        ..OcclusionMask::default()
    };
    match mask.shape {
        MaskShape::Rect | MaskShape::Polygon => {
            mask.rect = NormalizedRect {
                left,
                top,
                width: ratio("width", 0.2),
                height: ratio("height", 0.1),
            };
        }
        MaskShape::Ellipse => {
            let width = ratio("width", 0.0);
            let height = ratio("height", 0.0);
            mask.rect = NormalizedRect {
                left,
                top,
                width: if width > 0.0 {
                    width
                } else {
                    ratio("rx", 0.1) * 2.0
                },
                height: if height > 0.0 {
                    height
                } else {
                    ratio("ry", 0.05) * 2.0
                },
            };
        }
        MaskShape::Text => {
            let text =
                shape.properties.get("text").cloned().unwrap_or_default();
            let scale = shape
                .properties
                .get("scale")
                .and_then(|value| parse_scale(value))
                .unwrap_or(1.0);
            mask.font_size = (ratio("fs", 0.05) * scale).max(MIN_MASK_SIZE);
            mask.rect = label_rect((left, top), &text, mask.font_size);
            mask.text = text;
        }
    }
    if mask.shape == MaskShape::Polygon {
        mask.points = shape
            .properties
            .get("points")
            .map(|value| polygon_points(value))
            .unwrap_or_default();
        if mask.points.len() < 3 {
            mask.points = rect_outline(mask.rect);
        }
        if let Some(bounds) = outline_bounds(&mask.points) {
            mask.rect = bounds;
        }
    }
    mask
}

fn polygon_points(text: &str) -> Vec<(f32, f32)> {
    text.split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            Some((parse_ratio(x)?, parse_ratio(y)?))
        })
        .collect()
}

/// Opens the image picker and sets the picture the masks sit on.
#[expect(
    clippy::excessive_nesting,
    reason = "one file dialog, its copy, and the field it resets"
)]
pub(super) fn upload_image(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose image".to_owned(),
        ..FileDialogOptions::default()
    }
    .filter("Images", &IMAGE_EXTENSIONS);
    tx.open_file(options, move |s: &mut AppState, result, _tx| {
        let Some(path) = result.ok().flatten() else {
            return;
        };
        let media_dir = s.options.paths.media_dir.clone();
        match import_image(&path, &media_dir) {
            Ok(name) => {
                if s.add.occlusion.image.as_deref() != Some(name.as_str()) {
                    s.add.occlusion.masks.clear();
                }
                s.add.occlusion.image = Some(name);
                s.add.errors.remove("occlusion");
            }
            Err(error) => {
                s.toast(
                    ToastKind::Error,
                    format!("Could not upload image: {error}"),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;

    use super::{Occlusion, OcclusionMode};
    use ranki_model::occlusion::{
        MaskShape, NormalizedRect, OcclusionMask, occlusion_field,
    };

    #[test]
    fn loading_a_note_starts_from_that_notes_own_mode() {
        let mut occlusion = Occlusion::default();
        occlusion.load(
            "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2:oi=1}}",
            "<img src=\"diagram.png\">",
        );
        assert_eq!(occlusion.mode, OcclusionMode::HideAllGuessOne);
        assert_eq!(occlusion.image.as_deref(), Some("diagram.png"));

        // The next note has no oi marker, so it must not inherit the last one.
        occlusion.load(
            "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2}}",
            "<img src=\"other.png\">",
        );
        assert_eq!(occlusion.mode, OcclusionMode::HideOneGuessOne);
        assert_eq!(occlusion.masks.len(), 1);
        assert_eq!(occlusion.masks[0].ordinal, 1);
    }

    #[test]
    fn loading_reads_every_shape_and_its_ordinal() {
        let mut occlusion = Occlusion::default();
        occlusion.load(
            concat!(
                "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2}}<br>",
                "{{c2::image-occlusion:ellipse:left=0.4:top=0.1:rx=0.08:ry=0.06}}<br>",
                "{{c3::image-occlusion:polygon:left=0.6:top=0.5:width=0.2:height=0.2:points=0.6,0.5 0.8,0.5 0.7,0.7}}<br>",
                "{{c0::image-occlusion:text:left=0.05:top=0.05:text=Title:scale=1:fs=0.06}}"
            ),
            "<img src=\"diagram.png\">",
        );
        let shapes: Vec<_> =
            occlusion.masks.iter().map(|mask| mask.shape).collect();
        assert_eq!(
            shapes,
            [
                MaskShape::Rect,
                MaskShape::Ellipse,
                MaskShape::Polygon,
                MaskShape::Text
            ]
        );
        let ordinals: Vec<_> =
            occlusion.masks.iter().map(|mask| mask.ordinal).collect();
        assert_eq!(ordinals, [1, 2, 3, 0]);
        assert!((occlusion.masks[1].rect.width - 0.16).abs() < 1e-6);
        assert_eq!(occlusion.masks[2].points.len(), 3);
        assert_eq!(occlusion.masks[3].text, "Title");
    }

    #[test]
    fn switching_shape_keeps_the_ordinal_the_mask_already_had() {
        let mut occlusion = Occlusion {
            image: Some("diagram.png".to_owned()),
            masks: vec![
                OcclusionMask::rect(
                    NormalizedRect {
                        left: 0.1,
                        top: 0.1,
                        width: 0.2,
                        height: 0.2,
                    },
                    2,
                ),
                OcclusionMask::rect(
                    NormalizedRect {
                        left: 0.5,
                        top: 0.5,
                        width: 0.2,
                        height: 0.2,
                    },
                    3,
                ),
            ],
            ..Occlusion::default()
        };
        occlusion.selected = Some(0);

        occlusion.set_shape(MaskShape::Polygon);
        assert_eq!(
            occlusion.masks[0].ordinal, 2,
            "a shape switch keeps the card, gaps and all"
        );
        assert_eq!(occlusion.masks[1].ordinal, 3);

        occlusion.set_shape(MaskShape::Text);
        assert_eq!(occlusion.masks[0].ordinal, 0, "a label hides no card");
        occlusion.set_shape(MaskShape::Rect);
        assert_eq!(
            occlusion.masks[0].ordinal, 1,
            "leaving the label takes the smallest free ordinal"
        );
    }

    #[test]
    fn a_scaled_label_keeps_the_size_anki_gave_it() {
        let mut occlusion = Occlusion::default();
        occlusion.load(
            "{{c0::image-occlusion:text:left=0.1:top=0.1:text=Title:scale=1.5:fs=0.05}}",
            "",
        );
        assert!((occlusion.masks[0].font_size - 0.075).abs() < 1e-6);
    }

    #[test]
    fn a_label_keeps_the_cloze_number_anki_stored_on_it() {
        let mut occlusion = Occlusion::default();
        occlusion.load(
            "{{c3::image-occlusion:text:left=0.1:top=0.1:text=Note:scale=1:fs=0.05}}",
            "",
        );
        assert_eq!(occlusion.masks[0].ordinal, 3);
    }

    fn permille(value: u32) -> f32 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "permille test values are exact in f32"
        )]
        let scaled = value as f32;
        scaled / 1_000.0
    }

    fn close(left: f32, right: f32) -> bool {
        (left - right).abs() <= 0.000_25
    }

    fn mask_strategy() -> impl Strategy<Value = OcclusionMask> {
        let fields =
            (0u32..1_000, 0u32..1_000, 0u32..1_000, 0u32..1_000, 0u32..6);
        let points = (vec((0u32..1_000, 0u32..1_000), 3..7), 0u32..6);
        let text = (
            0u32..1_000,
            0u32..1_000,
            vec(
                select(vec![
                    "Hello",
                    "A",
                    "x::y",
                    "a:b",
                    "back\\slash",
                    "two words",
                ]),
                1..4,
            ),
            10u32..500,
            0u32..6,
        );
        prop_oneof![
            fields
                .clone()
                .prop_map(|(left, top, width, height, ordinal)| {
                    OcclusionMask {
                        shape: MaskShape::Rect,
                        rect: NormalizedRect {
                            left: permille(left),
                            top: permille(top),
                            width: permille(width),
                            height: permille(height),
                        },
                        ordinal,
                        ..OcclusionMask::default()
                    }
                }),
            fields.prop_map(|(left, top, width, height, ordinal)| {
                OcclusionMask {
                    shape: MaskShape::Ellipse,
                    rect: NormalizedRect {
                        left: permille(left),
                        top: permille(top),
                        width: permille(width),
                        height: permille(height),
                    },
                    ordinal,
                    ..OcclusionMask::default()
                }
            }),
            points.prop_map(|(raw_points, ordinal)| OcclusionMask {
                shape: MaskShape::Polygon,
                rect: NormalizedRect {
                    left: 0.0,
                    top: 0.0,
                    width: 0.2,
                    height: 0.1,
                },
                points: raw_points
                    .iter()
                    .map(|(x, y)| (permille(*x), permille(*y)))
                    .collect(),
                ordinal,
                ..OcclusionMask::default()
            }),
            text.prop_map(|(left, top, words, font, ordinal)| OcclusionMask {
                shape: MaskShape::Text,
                rect: NormalizedRect {
                    left: permille(left),
                    top: permille(top),
                    width: 0.0,
                    height: 0.0,
                },
                text: words.join(" "),
                font_size: permille(font),
                ordinal,
                ..OcclusionMask::default()
            }),
        ]
    }

    // fab41c51 and 7f899b97: loading a stored note must seed the mode it
    // was saved with and map every shape back onto its mask.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn stored_masks_load_back_onto_the_canvas(
            masks in vec(mask_strategy(), 0..5),
            hides_all in any::<bool>(),
        ) {
            let field = occlusion_field(&masks, hides_all);
            let mut occlusion = Occlusion::default();
            occlusion.load(&field, "");
            prop_assert_eq!(occlusion.masks.len(), masks.len());
            let want_mode = if hides_all && !masks.is_empty() {
                OcclusionMode::HideAllGuessOne
            } else {
                OcclusionMode::HideOneGuessOne
            };
            prop_assert_eq!(occlusion.mode, want_mode);
            for (got, want) in occlusion.masks.iter().zip(&masks) {
                prop_assert_eq!(got.shape, want.shape);
                prop_assert_eq!(got.ordinal, want.ordinal);
                match want.shape {
                    MaskShape::Rect | MaskShape::Ellipse => {
                        prop_assert!(close(got.rect.left, want.rect.left), "{}", got.rect.left);
                        prop_assert!(close(got.rect.top, want.rect.top), "{}", got.rect.top);
                        prop_assert!(close(got.rect.width, want.rect.width), "{}", got.rect.width);
                        prop_assert!(close(got.rect.height, want.rect.height), "{}", got.rect.height);
                    }
                    MaskShape::Polygon => {
                        prop_assert_eq!(got.points.len(), want.points.len());
                        for ((gx, gy), (wx, wy)) in got.points.iter().zip(&want.points) {
                            prop_assert!(close(*gx, *wx), "{} vs {}", gx, wx);
                            prop_assert!(close(*gy, *wy), "{} vs {}", gy, wy);
                        }
                        let min_x = want.points.iter().map(|point| point.0).fold(f32::INFINITY, f32::min);
                        let max_x = want.points.iter().map(|point| point.0).fold(f32::NEG_INFINITY, f32::max);
                        let min_y = want.points.iter().map(|point| point.1).fold(f32::INFINITY, f32::min);
                        let max_y = want.points.iter().map(|point| point.1).fold(f32::NEG_INFINITY, f32::max);
                        prop_assert!(close(got.rect.left, min_x), "{}", got.rect.left);
                        prop_assert!(close(got.rect.top, min_y), "{}", got.rect.top);
                        prop_assert!(close(got.rect.width, max_x - min_x), "{}", got.rect.width);
                        prop_assert!(close(got.rect.height, max_y - min_y), "{}", got.rect.height);
                    }
                    MaskShape::Text => {
                        prop_assert_eq!(got.text.clone(), want.text.clone());
                        prop_assert!(close(got.font_size, want.font_size), "{}", got.font_size);
                        // Expected box recomputed inline, so the glyph
                        // factor in `label_rect` is pinned here too.
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "generated labels are short"
                        )]
                        let glyphs = want.text.chars().count() as f32;
                        let want_width =
                            (got.font_size * 0.55 * glyphs.max(1.0))
                                .min(1.0 - want.rect.left);
                        let want_height = got.font_size.min(1.0 - want.rect.top);
                        let want_rect = NormalizedRect {
                            left: want.rect.left,
                            top: want.rect.top,
                            width: want_width,
                            height: want_height,
                        };
                        prop_assert!(close(got.rect.left, want_rect.left), "{}", got.rect.left);
                        prop_assert!(close(got.rect.top, want_rect.top), "{}", got.rect.top);
                        prop_assert!(close(got.rect.width, want_rect.width), "{}", got.rect.width);
                        prop_assert!(close(got.rect.height, want_rect.height), "{}", got.rect.height);
                    }
                }
            }
        }
    }
}
