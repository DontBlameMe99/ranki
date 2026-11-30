//! Image occlusion: mask geometry, the drawing state, and image upload.

use ranki_model::occlusion::{
    IMAGE_EXTENSIONS, MaskShape, NormalizedRect, OcclusionMask, contain_rect,
    default_mask, image_field, import_image,
};
use rune::{FileDialogOptions, PointerButton, Tx};

use crate::app::{State as AppState, ToastKind};

use super::fields::field_at;
use super::preview::update_preview;

const MIN_MASK_SIZE: f32 = 0.01;

/// How inactive masks behave on the answer side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum OcclusionMode {
    #[default]
    HideAllGuessOne,
    HideOneGuessOne,
}

impl OcclusionMode {
    pub(super) fn hides_inactive(self) -> bool {
        self == Self::HideOneGuessOne
    }
}

/// One held pointer gesture in the occlusion canvas.
#[derive(Clone, Copy, Debug)]
pub(super) enum DragState {
    Draw {
        start: (f32, f32),
        end: (f32, f32),
    },
    Move {
        index: usize,
        start: (f32, f32),
        rect: NormalizedRect,
    },
    Resize {
        index: usize,
        anchor: (f32, f32),
        moves_right: bool,
        moves_down: bool,
        moved: bool,
    },
}

/// Image occlusion authoring state, all geometry relative to the image.
#[derive(Default)]
pub(super) struct Occlusion {
    pub(super) image: Option<String>,
    pub(super) image_size: Option<(f32, f32)>,
    pub(super) masks: Vec<OcclusionMask>,
    pub(super) selected: Option<usize>,
    pub(super) mode: OcclusionMode,
    pub(super) drag: Option<DragState>,
    pub(super) canvas: (f32, f32),
}
#[expect(
    clippy::excessive_nesting,
    clippy::wildcard_enum_match_arm,
    clippy::too_many_arguments,
    reason = "pointer geometry uses the old occlusion algorithm"
)]
impl Occlusion {
    pub(super) fn image_rect(&self) -> NormalizedRect {
        match self.image_size {
            Some(size) if self.canvas.0 > 0.0 && self.canvas.1 > 0.0 => {
                contain_rect(size, self.canvas)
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
    ) -> Option<(f32, f32)> {
        if canvas.0 <= 0.0 || canvas.1 <= 0.0 {
            return None;
        }
        let rect = self.image_rect();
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
        button: PointerButton,
    ) -> bool {
        if self.image.is_none() {
            return false;
        }
        let Some(point) = self.point(local, canvas) else {
            return false;
        };
        let hit = self.mask_at(point);
        if hit.is_some() || matches!(button, PointerButton::Primary) {
            self.selected = hit;
        }
        self.drag = match button {
            PointerButton::Primary => Some(if let Some(index) = hit {
                let rect = self.masks.get(index).map_or(
                    NormalizedRect {
                        left: 0.0,
                        top: 0.0,
                        width: 0.0,
                        height: 0.0,
                    },
                    |mask| mask.rect,
                );
                DragState::Move {
                    index,
                    start: point,
                    rect,
                }
            } else {
                DragState::Draw {
                    start: point,
                    end: point,
                }
            }),
            PointerButton::Secondary => hit.and_then(|index| {
                let rect = self.masks.get(index)?.rect;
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
                    moved: false,
                })
            }),
            _ => None,
        };
        self.drag.is_some()
    }

    pub(super) fn drag_to(
        &mut self,
        local: (f32, f32),
        canvas: (f32, f32),
    ) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        let Some(point) = self.point(local, canvas) else {
            return false;
        };
        match drag {
            DragState::Draw { start, .. } => {
                self.drag = Some(DragState::Draw { start, end: point });
            }
            DragState::Move { index, start, rect } => {
                if let Some(mask) = self.masks.get_mut(index) {
                    mask.rect.left = (rect.left + point.0 - start.0)
                        .clamp(0.0, 1.0 - rect.width);
                    mask.rect.top = (rect.top + point.1 - start.1)
                        .clamp(0.0, 1.0 - rect.height);
                }
            }
            DragState::Resize {
                index,
                anchor,
                moves_right,
                moves_down,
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
                    mask.rect = rect;
                }
                self.drag = Some(DragState::Resize {
                    index,
                    anchor,
                    moves_right,
                    moves_down,
                    moved: true,
                });
            }
        }
        true
    }

    pub(super) fn finish(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        match drag {
            DragState::Draw { start, end } => {
                if let Some(rect) = NormalizedRect::from_points(start, end) {
                    self.masks.push(OcclusionMask {
                        shape: MaskShape::Rect,
                        rect,
                    });
                    self.selected = self.masks.len().checked_sub(1);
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
        match self.drag? {
            DragState::Draw { start, end } => {
                NormalizedRect::from_points(start, end)
            }
            _ => None,
        }
    }
    pub(super) fn add_mask(&mut self) {
        if self.image.is_some() {
            let index = self.masks.len();
            self.masks.push(default_mask(index));
            self.selected = Some(index);
        }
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
    }

    pub(super) fn clear(&mut self) {
        self.image = None;
        self.image_size = None;
        self.masks.clear();
        self.selected = None;
        self.drag = None;
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::excessive_nesting,
    reason = "one file dialog and its two targets"
)]
pub(super) fn upload_image(
    _state: &mut AppState,
    index: usize,
    tx: &mut Tx,
    occlusion: bool,
) {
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
                if occlusion {
                    if s.add.occlusion.image.as_deref() != Some(name.as_str()) {
                        s.add.occlusion.masks.clear();
                    }
                    s.add.occlusion.image_size = None;
                    s.add.occlusion.image = Some(name);
                    s.add.errors.remove("occlusion");
                } else {
                    let markup = image_field(&name);
                    field_at(&mut s.add, index).insert(&markup);
                    update_preview(s);
                }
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
