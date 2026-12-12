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
        from_corner: bool,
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

    /// The `Resize` drag the secondary press starts, reused by a primary
    /// press that lands on a selected mask corner. Touch has no secondary
    /// press, so without the corner grab a mask cannot be resized by finger.
    fn resize_drag(
        &self,
        index: usize,
        point: (f32, f32),
        from_corner: bool,
    ) -> Option<DragState> {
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
            from_corner,
        })
    }

    /// Whether `local` sits within a finger's reach of one of the mask's
    /// corners, in canvas points. The zone is capped at a quarter of the
    /// mask size per axis so a small mask keeps a moveable middle.
    fn near_corner(
        &self,
        index: usize,
        local: (f32, f32),
        canvas: (f32, f32),
        size: Option<(f32, f32)>,
    ) -> bool {
        let Some(mask) = self.masks.get(index) else {
            return false;
        };
        let img = self.image_rect(size);
        let rect = mask.rect;
        let x0 = (img.left + rect.left * img.width) * canvas.0;
        let x1 = (img.left + (rect.left + rect.width) * img.width) * canvas.0;
        let y0 = (img.top + rect.top * img.height) * canvas.1;
        let y1 = (img.top + (rect.top + rect.height) * img.height) * canvas.1;
        let tol_x = 18.0_f32.min((x1 - x0).abs() * 0.25);
        let tol_y = 18.0_f32.min((y1 - y0).abs() * 0.25);
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .iter()
            .any(|(cx, cy)| {
                (local.0 - cx).abs() <= tol_x && (local.1 - cy).abs() <= tol_y
            })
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
        let was_selected = self.selected;
        if hit.is_some() || matches!(button, PointerButton::Primary) {
            self.selected = hit;
            self.sync_label();
        }
        let corner_resize = if matches!(button, PointerButton::Primary) {
            hit.filter(|index| {
                was_selected == hit
                    && self.near_corner(*index, local, canvas, size)
            })
            .and_then(|index| self.resize_drag(index, point, true))
        } else {
            None
        };
        self.drag = match button {
            PointerButton::Primary => corner_resize.or_else(|| {
                Some(if let Some(index) = hit {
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
                })
            }),
            PointerButton::Secondary => {
                hit.and_then(|index| self.resize_drag(index, point, false))
            }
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
                from_corner,
            } => {
                // A stored mask can extend past the image edge, which
                // would push the size past 1.0 and invert the clamp.
                let width = (if moves_right {
                    point.0 - anchor.0
                } else {
                    anchor.0 - point.0
                })
                .max(MIN_MASK_SIZE)
                .min(1.0);
                let height = (if moves_down {
                    point.1 - anchor.1
                } else {
                    anchor.1 - point.1
                })
                .max(MIN_MASK_SIZE)
                .min(1.0);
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
                if (moved || from_corner)
                    && let Some(mask) = self.masks.get_mut(index)
                {
                    resize(mask, &snapshot, rect);
                }
                DragState::Resize {
                    index,
                    anchor,
                    moves_right,
                    moves_down,
                    snapshot,
                    moved: true,
                    from_corner,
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
                from_corner: false,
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
    mask.extra_properties = extra_properties(shape);
    mask
}

/// Properties the editor does not read ride along untouched, so saving a
/// mask never drops keys a newer Anki wrote. `oi` is the editor mode.
fn extra_properties(shape: &ShapeMask) -> Vec<(String, String)> {
    const KNOWN: [&str; 12] = [
        "left", "top", "width", "height", "rx", "ry", "points", "text",
        "scale", "fs", "oi", "shape",
    ];
    shape
        .properties
        .iter()
        .filter(|(key, _)| !KNOWN.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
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

    // fab41c51 and 7f899b97: loading a stored note must seed the mode it
    // was saved with and map every shape back onto its mask.

    #[test]
    fn primary_corner_grab_resizes_selected_mask_by_finger() {
        use super::*;

        fn seeded() -> Occlusion {
            Occlusion {
                image: Some(String::from("diagram.png")),
                masks: vec![OcclusionMask {
                    shape: MaskShape::Rect,
                    rect: NormalizedRect {
                        left: 0.2,
                        top: 0.2,
                        width: 0.4,
                        height: 0.3,
                    },
                    ..OcclusionMask::default()
                }],
                selected: Some(0),
                canvas: (400.0, 400.0),
                ..Occlusion::default()
            }
        }

        // Near the top-left corner (80,80 in canvas points): resize from a
        // finger press, anchored on the opposite corner.
        let mut state = seeded();
        assert!(state.press(
            (88.0, 88.0),
            (400.0, 400.0),
            None,
            PointerButton::Primary
        ));
        assert!(
            matches!(state.drag, Some(DragState::Resize { index: 0, .. })),
            "corner grab should resize, got {:?}",
            state.drag
        );
        assert!(state.drag_to((40.0, 40.0), (400.0, 400.0), None));
        let rect = state.masks[0].rect;
        assert!((rect.left - 0.1).abs() < 0.01, "left moved: {rect:?}");
        assert!((rect.top - 0.1).abs() < 0.01, "top moved: {rect:?}");
        assert!((rect.width - 0.5).abs() < 0.01, "width grew: {rect:?}");
        assert!((rect.height - 0.4).abs() < 0.01, "height grew: {rect:?}");

        // A corner tap that never drags must not delete the mask. That
        // click-to-delete stays secondary-only.
        let mut state = seeded();
        assert!(state.press(
            (88.0, 88.0),
            (400.0, 400.0),
            None,
            PointerButton::Primary
        ));
        state.finish();
        assert_eq!(state.masks.len(), 1, "corner tap must keep the mask");
        // Interior grab on the already-selected mask still moves it.
        let mut state = seeded();
        assert!(state.press(
            (160.0, 140.0),
            (400.0, 400.0),
            None,
            PointerButton::Primary
        ));
        assert!(
            matches!(state.drag, Some(DragState::Move { index: 0, .. })),
            "interior grab should move, got {:?}",
            state.drag
        );

        // A stored mask can extend past the image edge (left 0.9 plus
        // width 0.2). Resizing it must bound the size instead of
        // inverting the clamp range, which panics.
        let mut state = seeded();
        state.masks[0].rect = NormalizedRect {
            left: 0.9,
            top: 0.2,
            width: 0.2,
            height: 0.3,
        };
        assert!(state.press(
            (362.0, 82.0),
            (400.0, 400.0),
            None,
            PointerButton::Primary
        ));
        assert!(state.drag_to((0.0, 80.0), (400.0, 400.0), None));
        let rect = state.masks[0].rect;
        assert!(rect.width <= 1.0, "width bounded: {rect:?}");
        assert!(rect.left >= 0.0, "left in bounds: {rect:?}");
    }
}
