//! Image-occlusion authoring: mask geometry, drawing canvas, and image upload.
use ranki_model::occlusion::{
    IMAGE_EXTENSIONS, MaskShape, NormalizedRect, OcclusionMask, contain_rect,
    default_mask, image_field, import_image,
};
use rune::{
    Drag, El, FileDialogOptions, Phase, PointerButton, SurfaceFit, Tx, col, el,
    row, text, tok::TextStyle,
};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind},
    components, theme,
};

use super::{
    actions::{update_preview, validation},
    widgets::field_at,
};

const OCCLUSION_HEIGHT: f32 = 320.0;
const MIN_MASK_SIZE: f32 = 0.01;
/// Which markup property a color choice edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    Text,
    Background,
}

impl ColorTarget {
    pub(super) const fn property(self) -> &'static str {
        match self {
            Self::Text => "color",
            Self::Background => "background-color",
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Text => "Text color",
            Self::Background => "Background color",
        }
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
    fn image_rect(&self) -> NormalizedRect {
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

    fn press(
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

    fn drag_to(&mut self, local: (f32, f32), canvas: (f32, f32)) -> bool {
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

    fn finish(&mut self) -> bool {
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
                    let _ = self.masks.remove(index);
                    true
                } else {
                    false
                }
            }
            DragState::Move { .. } | DragState::Resize { .. } => false,
        }
    }

    fn drag_rect(&self) -> Option<NormalizedRect> {
        match self.drag? {
            DragState::Draw { start, end } => {
                NormalizedRect::from_points(start, end)
            }
            _ => None,
        }
    }

    pub(super) fn clear(&mut self) {
        self.image = None;
        self.image_size = None;
        self.masks.clear();
        self.drag = None;
    }
}
/// Occlusion editor: image, masks, and the draw surface.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "one canvas and its mask layers"
)]
pub(super) fn occlusion_editor(
    state: &AppState,
    kit: &kit::Kit,
    style: theme::Style,
    colors: theme::Palette,
) -> El {
    let images = &state.add.occlusion;
    let mut editor = col()
        .gap(theme::SPACE_RELATED)
        .padding(theme::SPACE_BLOCK)
        .radius(18.0)
        .border(1.0, colors.surface1)
        .fill(colors.surface0)
        .child(
            row()
                .gap(theme::SPACE_GROUP)
                .items_center()
                .child(
                    text("OCCLUSION EDITOR")
                        .font(TextStyle::new(11.0, 700.0))
                        .color(colors.subtext),
                )
                .child(el().grow(1.0))
                .child(
                    components::button(
                        style,
                        components::ButtonTone::Primary,
                        "Add mask",
                    )
                    .h(32.0)
                    .px(theme::SPACE_RELATED)
                    .radius(10.0)
                    .on_press_tx(
                        |s: &mut AppState, tx: &mut Tx| {
                            if s.add.occlusion.image.is_some() {
                                let count = s.add.occlusion.masks.len();
                                s.add.occlusion.masks.push(default_mask(count));
                                s.add.errors.remove("masks");
                            }
                            tx.instant();
                        },
                    ),
                )
                .child(
                    components::button(
                        style,
                        components::ButtonTone::Neutral,
                        if images.image.is_some() {
                            "Remove image"
                        } else {
                            "Upload image"
                        },
                    )
                    .h(32.0)
                    .px(theme::SPACE_RELATED)
                    .radius(10.0)
                    .on_press_tx(
                        |s: &mut AppState, tx: &mut Tx| {
                            if s.add.occlusion.image.is_some() {
                                s.add.occlusion.clear();
                                tx.instant();
                            } else {
                                upload_image(s, 0, tx, true);
                            }
                        },
                    ),
                ),
        );

    let mut canvas = row()
        .key("io-canvas")
        .w_full()
        .h(OCCLUSION_HEIGHT)
        .items_center()
        .justify_center()
        .radius(16.0)
        .clip_rounded(16.0)
        .border(1.0, colors.surface1)
        .fill(colors.mantle)
        .pointer_buttons([PointerButton::Secondary])
        .touch_drags_at_once()
        .on_layout_tx(|s: &mut AppState, rect, _| {
            let size = (rect[2], rect[3]);
            if s.add.occlusion.canvas != size {
                s.add.occlusion.canvas = size;
            }
        })
        .on_drag(|s: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            let canvas_size = s.add.occlusion.canvas;
            let moved = match drag.phase {
                Phase::Down => s.add.occlusion.press(
                    (drag.x, drag.y),
                    canvas_size,
                    tx.button(),
                ),
                Phase::Move => {
                    s.add.occlusion.drag_to((drag.x, drag.y), canvas_size)
                }
                Phase::Up if !drag.cancelled() => s.add.occlusion.finish(),
                Phase::Up => s.add.occlusion.drag.take().is_some(),
            };
            if moved {
                s.add.errors.remove("masks");
                tx.instant();
            }
        });
    if let Some(name) = images.image.as_deref() {
        let path = state.options.paths.media_dir.join(name);
        if let Some(cache) = state.images.as_ref() {
            let image = cache.file(path.clone(), OCCLUSION_HEIGHT, 1.0);
            canvas = canvas.child(
                el().key("io-image")
                    .w_full()
                    .h(OCCLUSION_HEIGHT)
                    .on_layout_tx(move |s: &mut AppState, _, _| {
                        let size = s.images.as_ref().and_then(|cache| {
                            cache
                                .file(&path, OCCLUSION_HEIGHT, 1.0)
                                .intrinsic_size()
                        });
                        if let Some([width, height]) = size {
                            let next = (width, height);
                            if s.add.occlusion.image_size != Some(next) {
                                s.add.occlusion.image_size = Some(next);
                            }
                        }
                    })
                    .pixels_fit(image.pixels(), SurfaceFit::Fit),
            );
        }
    } else {
        canvas = canvas.child(
            text("Upload an image, then drag to draw masks")
                .color(colors.overlay),
        );
    }
    let fitted = images.image_rect();
    let cw = images.canvas.0;
    let ch = images.canvas.1;
    let position = |rect: NormalizedRect| -> (f32, f32, f32, f32) {
        (
            fitted.left * cw + rect.left * fitted.width * cw,
            fitted.top * ch + rect.top * fitted.height * ch,
            rect.width * fitted.width * cw,
            rect.height * fitted.height * ch,
        )
    };
    for (number, mask) in images.masks.iter().enumerate() {
        let (x, y, w, h) = position(mask.rect);
        canvas = canvas.child(
            col()
                .absolute(x, y)
                .size(w.max(1.0), h.max(1.0))
                .items_center()
                .justify_center()
                .radius(4.0)
                .fill(theme::alpha(colors.red, 0.28))
                .border(1.0, colors.red)
                .child(
                    text(format!("c{}", number.saturating_add(1)))
                        .font(TextStyle::new(11.0, 600.0))
                        .color(colors.crust),
                )
                .child(
                    row()
                        .absolute(w - 18.0, 0.0)
                        .size(18.0, 18.0)
                        .center()
                        .radius(9.0)
                        .fill(colors.crust)
                        .role("button")
                        .label("Remove mask")
                        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                            if number < s.add.occlusion.masks.len() {
                                let _ = s.add.occlusion.masks.remove(number);
                            }
                            tx.instant();
                        })
                        .child(text("×").color(colors.red)),
                ),
        );
    }
    if let Some(rect) = images.drag_rect() {
        let (x, y, w, h) = position(rect);
        canvas = canvas.child(
            el().absolute(x, y)
                .size(w, h)
                .border(1.0, colors.mauve)
                .border_dash(4.0, 3.0),
        );
    }
    editor = editor.child(canvas)
        .child(text("Drag to draw or move. Right-drag a mask to resize. Ctrl+M adds a mask, Ctrl+Shift+M removes the last one.")
            .font(TextStyle::new(11.0, 400.0)).color(colors.overlay));
    if let Some(error) = state.add.errors.get("occlusion") {
        editor = editor.child(validation(error, colors));
    }
    if let Some(error) = state.add.errors.get("masks") {
        editor = editor.child(validation(error, colors));
    }
    let _ = kit;
    editor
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
