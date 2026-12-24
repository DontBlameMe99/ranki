use ranki_model::{
    image_occlusion::{ShapeKind, ShapeMask},
    media::IMAGE_EXTENSIONS,
    occlusion::{
        NormalizedRect, OcclusionMask, contain_rect, default_mask,
        import_image, label_rect, outline_bounds, parse_ratio, parse_scale,
    },
    parse_image_occlusion_field,
};
use rune::{FileDialogOptions, PointerButton, TextEdit, Tx};
use std::path::Path;

use crate::app::{State as AppState, ToastKind};
use crate::card_view::{MediaKind, media_refs};

const MIN_MASK_SIZE: f32 = 0.01;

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

#[derive(Clone, Copy)]
pub(super) struct CanvasPointer {
    pub(super) local: (f32, f32),
    pub(super) canvas: (f32, f32),
    pub(super) size: Option<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizeGrip {
    Edge,
    Corner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizeDirection {
    LeftUp,
    RightUp,
    LeftDown,
    RightDown,
}

impl ResizeDirection {
    const fn from_point(rect: NormalizedRect, point: (f32, f32)) -> Self {
        let right = point.0 >= rect.left + rect.width / 2.0;
        let down = point.1 >= rect.top + rect.height / 2.0;
        match (right, down) {
            (false, false) => Self::LeftUp,
            (true, false) => Self::RightUp,
            (false, true) => Self::LeftDown,
            (true, true) => Self::RightDown,
        }
    }

    const fn right(self) -> bool {
        matches!(self, Self::RightUp | Self::RightDown)
    }

    const fn down(self) -> bool {
        matches!(self, Self::LeftDown | Self::RightDown)
    }

    const fn anchor(self, rect: NormalizedRect) -> (f32, f32) {
        (
            if self.right() {
                rect.left
            } else {
                rect.left + rect.width
            },
            if self.down() {
                rect.top
            } else {
                rect.top + rect.height
            },
        )
    }
}

#[derive(Clone, Debug)]
pub(super) struct MoveDrag {
    index: usize,
    start: (f32, f32),
    snapshot: Snapshot,
}

impl MoveDrag {
    fn apply(&self, masks: &mut [OcclusionMask], point: (f32, f32)) {
        let Some(mask) = masks.get_mut(self.index) else {
            return;
        };
        let left_allowed = 1.0 - self.snapshot.rect.width;
        let top_allowed = 1.0 - self.snapshot.rect.height;
        let left = (self.snapshot.rect.left + point.0 - self.start.0)
            .clamp(0.0, left_allowed.max(0.0));
        let top = (self.snapshot.rect.top + point.1 - self.start.1)
            .clamp(0.0, top_allowed.max(0.0));
        let dx = left - self.snapshot.rect.left;
        let dy = top - self.snapshot.rect.top;
        mask.rect.left = left;
        mask.rect.top = top;
        translate_points(mask, &self.snapshot, (dx, dy));
    }
}

#[derive(Clone, Debug)]
pub(super) struct ResizeDrag {
    index: usize,
    anchor: (f32, f32),
    direction: ResizeDirection,
    snapshot: Snapshot,
    moved: bool,
    grip: ResizeGrip,
}

impl ResizeDrag {
    fn new(mask: &OcclusionMask, index: usize, point: (f32, f32)) -> Self {
        let rect = mask.rect;
        let direction = ResizeDirection::from_point(rect, point);
        Self {
            index,
            anchor: direction.anchor(rect),
            direction,
            snapshot: Snapshot::of(mask),
            moved: false,
            grip: ResizeGrip::Edge,
        }
    }

    const fn corner(mut self) -> Self {
        self.grip = ResizeGrip::Corner;
        self
    }

    fn apply(&mut self, masks: &mut [OcclusionMask], point: (f32, f32)) {
        let width = (if self.direction.right() {
            point.0 - self.anchor.0
        } else {
            self.anchor.0 - point.0
        })
        .clamp(MIN_MASK_SIZE, 1.0);
        let height = (if self.direction.down() {
            point.1 - self.anchor.1
        } else {
            self.anchor.1 - point.1
        })
        .clamp(MIN_MASK_SIZE, 1.0);
        let rect = NormalizedRect {
            left: (if self.direction.right() {
                self.anchor.0
            } else {
                self.anchor.0 - width
            })
            .clamp(0.0, 1.0 - width),
            top: (if self.direction.down() {
                self.anchor.1
            } else {
                self.anchor.1 - height
            })
            .clamp(0.0, 1.0 - height),
            width,
            height,
        };
        if (self.moved || self.grip == ResizeGrip::Corner)
            && let Some(mask) = masks.get_mut(self.index)
        {
            resize(mask, &self.snapshot, rect);
        }
        self.moved = true;
    }
}

#[derive(Clone, Debug)]
pub(super) enum DragState {
    Draw { start: (f32, f32), end: (f32, f32) },
    Move(MoveDrag),
    Resize(ResizeDrag),
}

pub(super) struct Occlusion {
    pub(super) image: Option<String>,
    pub(super) masks: Vec<OcclusionMask>,
    pub(super) selected: Option<usize>,
    pub(super) hide_all: bool,
    pub(super) drag: Option<DragState>,
    pub(super) canvas: (f32, f32),
    pub(super) label: TextEdit,
}
impl Default for Occlusion {
    fn default() -> Self {
        Self {
            image: None,
            masks: Vec::new(),
            selected: None,
            hide_all: true,
            drag: None,
            canvas: (0.0, 0.0),
            label: TextEdit::new(""),
        }
    }
}

impl Occlusion {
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

    fn point(&self, view: CanvasPointer) -> Option<(f32, f32)> {
        if view.canvas.0 <= 0.0 || view.canvas.1 <= 0.0 {
            return None;
        }
        let rect = self.image_rect(view.size);
        let width = rect.width * view.canvas.0;
        let height = rect.height * view.canvas.1;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let x = (view.local.0 - rect.left * view.canvas.0) / width;
        let y = (view.local.1 - rect.top * view.canvas.1) / height;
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

    fn near_corner(&self, index: usize, view: CanvasPointer) -> bool {
        let Some(mask) = self.masks.get(index) else {
            return false;
        };
        let img = self.image_rect(view.size);
        let rect = mask.rect;
        let x0 = (img.left + rect.left * img.width) * view.canvas.0;
        let x1 =
            (img.left + (rect.left + rect.width) * img.width) * view.canvas.0;
        let y0 = (img.top + rect.top * img.height) * view.canvas.1;
        let y1 =
            (img.top + (rect.top + rect.height) * img.height) * view.canvas.1;
        let tol_x = 18.0_f32.min((x1 - x0).abs() * 0.25);
        let tol_y = 18.0_f32.min((y1 - y0).abs() * 0.25);
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .iter()
            .any(|(cx, cy)| {
                (view.local.0 - cx).abs() <= tol_x
                    && (view.local.1 - cy).abs() <= tol_y
            })
    }

    pub(super) fn press(
        &mut self,
        view: CanvasPointer,
        button: PointerButton,
    ) -> bool {
        if self.image.is_none() {
            return false;
        }
        let Some(point) = self.point(view) else {
            return false;
        };
        let hit = self.mask_at(point);
        let was_selected = self.selected;
        if hit.is_some() || matches!(button, PointerButton::Primary) {
            self.selected = hit;
            self.sync_label();
        }
        let corner_candidate = hit.filter(|&index| was_selected == Some(index));
        let corner_resize = if matches!(button, PointerButton::Primary) {
            corner_candidate
                .filter(|&index| self.near_corner(index, view))
                .and_then(|index| self.corner_drag(index, point))
        } else {
            None
        };
        self.drag = if matches!(button, PointerButton::Primary) {
            Some(corner_resize.unwrap_or_else(|| self.primary_drag(point, hit)))
        } else if matches!(button, PointerButton::Secondary) {
            hit.and_then(|index| self.edge_drag(index, point))
        } else {
            None
        };
        self.drag.is_some()
    }

    fn edge_drag(&self, index: usize, point: (f32, f32)) -> Option<DragState> {
        let mask = self.masks.get(index)?;
        Some(DragState::Resize(ResizeDrag::new(mask, index, point)))
    }

    fn corner_drag(
        &self,
        index: usize,
        point: (f32, f32),
    ) -> Option<DragState> {
        let mask = self.masks.get(index)?;
        Some(DragState::Resize(
            ResizeDrag::new(mask, index, point).corner(),
        ))
    }

    fn primary_drag(&self, point: (f32, f32), hit: Option<usize>) -> DragState {
        if let Some(index) = hit {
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
            return DragState::Move(MoveDrag {
                index,
                start: point,
                snapshot,
            });
        }
        DragState::Draw {
            start: point,
            end: point,
        }
    }

    pub(super) fn drag_to(&mut self, view: CanvasPointer) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let Some(point) = self.point(view) else {
            self.drag = Some(drag);
            return false;
        };
        self.drag = Some(self.updated_drag(drag, point));
        true
    }

    fn updated_drag(
        &mut self,
        drag: DragState,
        point: (f32, f32),
    ) -> DragState {
        match drag {
            DragState::Draw { start, .. } => {
                DragState::Draw { start, end: point }
            }
            DragState::Move(move_drag) => {
                move_drag.apply(&mut self.masks, point);
                DragState::Move(move_drag)
            }
            DragState::Resize(mut resize_drag) => {
                resize_drag.apply(&mut self.masks, point);
                DragState::Resize(resize_drag)
            }
        }
    }

    pub(super) fn finish(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        match drag {
            DragState::Draw { start, end } => self.finish_draw(start, end),
            DragState::Resize(resize)
                if !resize.moved && resize.grip == ResizeGrip::Edge =>
            {
                self.cancel_resize(resize.index)
            }
            DragState::Move { .. } | DragState::Resize { .. } => false,
        }
    }

    fn finish_draw(&mut self, start: (f32, f32), end: (f32, f32)) -> bool {
        let Some(rect) = NormalizedRect::from_points(start, end) else {
            return false;
        };
        let ordinal = self.next_ordinal(None);
        self.masks.push(OcclusionMask::rect(rect, ordinal));
        self.selected = self.masks.len().checked_sub(1);
        self.sync_label();
        true
    }

    fn cancel_resize(&mut self, index: usize) -> bool {
        if index >= self.masks.len() {
            return false;
        }
        self.remove_mask(index);
        true
    }

    pub(super) fn drag_rect(&self) -> Option<NormalizedRect> {
        if let DragState::Draw { start, end } = self.drag.as_ref()? {
            NormalizedRect::from_points(*start, *end)
        } else {
            None
        }
    }

    fn next_ordinal(&self, skip: Option<usize>) -> u32 {
        let mut ordinal = 1;
        while self
            .masks
            .iter()
            .enumerate()
            .any(|(index, mask)| Some(index) != skip && mask.ordinal == ordinal)
        {
            ordinal = ordinal.saturating_add(1);
        }
        ordinal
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

    pub(super) fn set_shape(&mut self, shape: ShapeKind) {
        let Some(index) = self.selected else {
            return;
        };
        if self.masks.get(index).is_none_or(|mask| mask.shape == shape) {
            return;
        }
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
            ShapeKind::Polygon => mask.points = rect_outline(mask.rect),
            ShapeKind::Text => prepare_text_mask(mask),
            ShapeKind::Rect | ShapeKind::Ellipse => {}
        }
        mask.shape = shape;
        mask.ordinal = ordinal;
        self.sync_label();
        if shape.is_label() {
            self.label.focused = true;
        }
    }

    pub(super) fn sync_label(&mut self) {
        let text = self
            .selected
            .and_then(|index| self.masks.get(index))
            .filter(|mask| mask.shape.is_label())
            .map_or_default(|mask| mask.text.clone());
        self.label.replace_text(text);
        self.label.set_caret(self.label.text.len());
    }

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

    pub(super) fn load(&mut self, occlusion: &str, image: &str) {
        self.clear();
        self.image = media_refs(image)
            .into_iter()
            .find(|media| media.kind == MediaKind::Image)
            .map(|media| media.name);
        self.hide_all = false;
        let shapes = parse_image_occlusion_field(occlusion).shapes;
        let hide_all = shapes.iter().any(|shape| {
            shape.properties.get("oi").is_some_and(|value| value == "1")
        });
        if hide_all {
            self.hide_all = true;
        }
        for shape in shapes {
            self.masks.push(mask_from_shape(&shape));
        }
        self.sync_label();
    }

    pub(super) fn clear(&mut self) {
        self.image = None;
        self.masks.clear();
        self.selected = None;
        self.hide_all = true;
        self.drag = None;
        self.label.replace_text(String::new());
    }
}

fn translate_points(
    mask: &mut OcclusionMask,
    snapshot: &Snapshot,
    shift: (f32, f32),
) {
    if mask.shape == ShapeKind::Polygon {
        mask.points = snapshot
            .points
            .iter()
            .map(|(x, y)| (x + shift.0, y + shift.1))
            .collect();
    }
}

fn prepare_text_mask(mask: &mut OcclusionMask) {
    if mask.text.is_empty() {
        mask.text = String::from("Label");
    }
    mask.font_size = mask.rect.height.max(MIN_MASK_SIZE);
    mask.rect =
        label_rect((mask.rect.left, mask.rect.top), &mask.text, mask.font_size);
}

fn finish_upload(state: &mut AppState, path: &Path) {
    let media_dir = state.options.paths.media_dir.clone();
    match import_image(path, &media_dir) {
        Ok(name) => {
            if state.add.occlusion.image.as_deref() != Some(name.as_str()) {
                state.add.occlusion.masks.clear();
            }
            state.add.occlusion.image = Some(name);
            state.add.errors.remove("occlusion");
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not upload image: {error}"),
            );
        }
    }
}

fn rect_outline(rect: NormalizedRect) -> Vec<(f32, f32)> {
    vec![
        (rect.left, rect.top),
        (rect.left + rect.width, rect.top),
        (rect.left + rect.width, rect.top + rect.height),
        (rect.left, rect.top + rect.height),
    ]
}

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

fn resize(mask: &mut OcclusionMask, before: &Snapshot, rect: NormalizedRect) {
    match mask.shape {
        ShapeKind::Polygon => {
            if before.rect.width > 0.0 && before.rect.height > 0.0 {
                mask.points = remap_points(&before.points, before.rect, rect);
            }
            mask.rect = rect;
        }
        ShapeKind::Text => {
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
        ShapeKind::Rect | ShapeKind::Ellipse => mask.rect = rect,
    }
}

pub(super) fn load(state: &mut AppState, fields: &[String]) {
    state.ui_add_card_occlusion_load(fields);
}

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
        shape: shape.shape,
        ordinal,
        ..OcclusionMask::default()
    };
    match mask.shape {
        ShapeKind::Rect | ShapeKind::Polygon => {
            mask.rect = NormalizedRect {
                left,
                top,
                width: ratio("width", 0.2),
                height: ratio("height", 0.1),
            };
        }
        ShapeKind::Ellipse => {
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
        ShapeKind::Text => {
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
    if mask.shape == ShapeKind::Polygon {
        mask.points = shape
            .properties
            .get("points")
            .map_or_default(|value| polygon_points(value));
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
        finish_upload(s, &path);
    });
}

impl AppState {
    pub(super) fn ui_add_card_occlusion_load(&mut self, fields: &[String]) {
        let field = fields.first().map_or("", String::as_str);
        let image = fields.get(1).map_or("", String::as_str);
        self.add.occlusion.load(field, image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> Occlusion {
        Occlusion {
            image: Some(String::from("diagram.png")),
            masks: vec![OcclusionMask {
                shape: ShapeKind::Rect,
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

    #[test]
    fn primary_corner_grab_resizes_selected_mask_by_finger() {
        let mut state = seeded();
        assert!(state.press(
            CanvasPointer {
                local: (88.0, 88.0),
                canvas: (400.0, 400.0),
                size: None
            },
            PointerButton::Primary
        ));
        assert!(
            matches!(
                state.drag,
                Some(DragState::Resize(ref resize)) if resize.index == 0
            ),
            "corner grab should resize, got {:?}",
            state.drag
        );
        assert!(state.drag_to(CanvasPointer {
            local: (40.0, 40.0),
            canvas: (400.0, 400.0),
            size: None
        }));
        let rect = state.masks[0].rect;
        assert!((rect.left - 0.1).abs() < 0.01, "left moved: {rect:?}");
        assert!((rect.top - 0.1).abs() < 0.01, "top moved: {rect:?}");
        assert!((rect.width - 0.5).abs() < 0.01, "width grew: {rect:?}");
        assert!((rect.height - 0.4).abs() < 0.01, "height grew: {rect:?}");
    }

    #[test]
    fn interior_grab_moves_and_bounds_resize() {
        let mut state = seeded();
        assert!(state.press(
            CanvasPointer {
                local: (88.0, 88.0),
                canvas: (400.0, 400.0),
                size: None
            },
            PointerButton::Primary
        ));
        state.finish();
        assert_eq!(state.masks.len(), 1, "corner tap must keep the mask");
        let mut state = seeded();
        assert!(state.press(
            CanvasPointer {
                local: (160.0, 140.0),
                canvas: (400.0, 400.0),
                size: None
            },
            PointerButton::Primary
        ));
        assert!(
            matches!(
                state.drag,
                Some(DragState::Move(ref moved)) if moved.index == 0
            ),
            "interior grab should move, got {:?}",
            state.drag
        );

        let mut state = seeded();
        state.masks[0].rect = NormalizedRect {
            left: 0.9,
            top: 0.2,
            width: 0.2,
            height: 0.3,
        };
        assert!(state.press(
            CanvasPointer {
                local: (362.0, 82.0),
                canvas: (400.0, 400.0),
                size: None
            },
            PointerButton::Primary
        ));
        assert!(state.drag_to(CanvasPointer {
            local: (0.0, 80.0),
            canvas: (400.0, 400.0),
            size: None
        }));
        let rect = state.masks[0].rect;
        assert!(rect.width <= 1.0, "width bounded: {rect:?}");
        assert!(rect.left >= 0.0, "left in bounds: {rect:?}");
    }
}
