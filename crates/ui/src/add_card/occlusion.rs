//! Image-occlusion authoring: mask geometry, drawing canvas, and image upload.
use ranki_model::occlusion::{
    IMAGE_EXTENSIONS, MaskShape, NormalizedRect, OcclusionMask, contain_rect,
    default_mask, image_field, import_image,
};
use rune::{
    Drag, El, FileDialogOptions, Phase, PointerButton, SurfaceFit, TextCase,
    Tx, col, el, row, text,
    tok::{Family, TextStyle},
};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind},
    components, icons, theme,
};

use super::style as s;
use super::{
    actions::{update_preview, validation},
    widgets::field_at,
};

const OCCLUSION_HEIGHT: f32 = s::CANVAS_MIN_H - 2.0 * s::CANVAS_PAD;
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

    fn drag_rect(&self) -> Option<NormalizedRect> {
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
/// Occlusion editor: image, masks, and the draw surface.
#[expect(
    clippy::too_many_arguments,
    reason = "one button owns style, tone, label, and font"
)]
fn header_button(
    style: theme::Style,
    tone: components::ButtonTone,
    label: &'static str,
    font: TextStyle,
) -> El {
    let shades = components::tone_shades(tone, style);
    components::interaction(
        shades,
        row()
            .role("button")
            .label(label)
            .h(44.0)
            .px(18.0)
            .gap(8.0)
            .items_center()
            .justify_center()
            .radius(12.0)
            .fill(shades.fill)
            .cursor(rune::Cursor::Pointer)
            .child(text(label).font(font).color(shades.ink)),
    )
}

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
    let nav_width = theme::nav_width(
        state
            .nav
            .width
            .or(state.options.ui_state.nav_width)
            .unwrap_or(theme::NAV_WIDTH),
    );
    let content_width = theme::page_width(state.width, nav_width);
    let wide = !theme::is_mobile_width(state.width)
        && content_width >= s::NARROW_WIDTH;

    let add_font = TextStyle::new(14.0, 600.0)
        .family(Family::Named("Inter, Liberation Sans"));
    let add_mask = header_button(
        style,
        components::ButtonTone::Primary,
        "Add mask",
        add_font,
    )
    .key("io-add-mask")
    .child(
        row()
            .key("io-add-mask-keycap")
            .px(8.0)
            .py(3.0)
            .radius(6.0)
            .fill(theme::alpha(colors.crust, 0.18))
            .child(text("Ctrl+M").font(s::keycap()).color(colors.crust)),
    )
    .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
        s.add.occlusion.add_mask();
        s.add.errors.remove("masks");
        tx.instant();
    });
    let image_label = if images.image.is_some() {
        "Remove image"
    } else {
        "Upload image"
    };
    let ghost_font = TextStyle::new(14.0, 500.0)
        .family(Family::Named("Inter, Liberation Sans"));
    let image_button = header_button(
        style,
        components::ButtonTone::Neutral,
        image_label,
        ghost_font,
    )
    .key("io-image-button")
    .fill(rune::Color::TRANSPARENT)
    .border(1.0, colors.surface0)
    .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
        if s.add.occlusion.image.is_some() {
            s.add.occlusion.clear();
            tx.instant();
        } else {
            upload_image(s, 0, tx, true);
        }
    });
    let mut editor = col()
        .key("io-editor")
        .w_full()
        .gap(0.0)
        .px(s::CARD_PAD_X)
        .py(s::CARD_PAD_Y)
        .radius(s::CARD_RADIUS)
        .border(1.0, colors.surface0)
        .fill(colors.base)
        .child(
            row()
                .key("io-header")
                .w_full()
                .gap(12.0)
                .items_center()
                .flex_wrap()
                .mb(s::OCCLUSION_HEADER_MB)
                .child(
                    text("Occlusion editor")
                        .font(s::occlusion_heading())
                        .text_case(TextCase::Uppercase)
                        .color(colors.subtext),
                )
                .child(el().grow(1.0))
                .child({
                    let buttons =
                        row().gap(8.0).child(add_mask).child(image_button);
                    if wide {
                        buttons
                    } else {
                        buttons.flex_wrap().w_full().min_w(0.0).justify_end()
                    }
                }),
        );

    let mut canvas = row()
        .key("io-canvas")
        .w_full()
        .min_w(0.0)
        .min_h(s::CANVAS_MIN_H)
        .padding(s::CANVAS_PAD)
        .items_center()
        .justify_center()
        .radius(16.0)
        .clip_rounded(16.0)
        .border(1.0, colors.surface0)
        .fill(colors.crust)
        .pointer_buttons([PointerButton::Secondary])
        .touch_drags_at_once()
        .on_layout_tx(|s: &mut AppState, rect, _| {
            let size = (
                (rect[2] - 2.0 * s::CANVAS_PAD).max(0.0),
                (rect[3] - 2.0 * s::CANVAS_PAD).max(0.0),
            );
            if s.add.occlusion.canvas != size {
                s.add.occlusion.canvas = size;
            }
        })
        .on_drag(|s: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            let canvas_size = s.add.occlusion.canvas;
            let local = (drag.x - s::CANVAS_PAD, drag.y - s::CANVAS_PAD);
            let moved = match drag.phase {
                Phase::Down => {
                    s.add.occlusion.press(local, canvas_size, tx.button())
                }
                Phase::Move => s.add.occlusion.drag_to(local, canvas_size),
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
                .font(theme::text_style(13.0, 400.0))
                .color(colors.overlay),
        );
    }
    let fitted = images.image_rect();
    let cw = images.canvas.0;
    let ch = images.canvas.1;
    let position = |rect: NormalizedRect| -> (f32, f32, f32, f32) {
        (
            s::CANVAS_PAD + fitted.left * cw + rect.left * fitted.width * cw,
            s::CANVAS_PAD + fitted.top * ch + rect.top * fitted.height * ch,
            rect.width * fitted.width * cw,
            rect.height * fitted.height * ch,
        )
    };
    for (number, mask) in images.masks.iter().enumerate() {
        let (x, y, w, h) = position(mask.rect);
        let selected = images.selected == Some(number);
        let outline = if selected { colors.peach } else { colors.mauve };
        let mut mask_el = col()
            .absolute(x, y)
            .size(w.max(1.0), h.max(1.0))
            .items_center()
            .justify_center()
            .radius(7.0)
            .fill(theme::alpha(colors.mauve, 0.88))
            .border(if selected { 2.5 } else { 1.5 }, outline)
            .child(
                text(format!("c{}", number.saturating_add(1)))
                    .font(
                        TextStyle::new(14.0, 700.0)
                            .family(Family::Named("Inter, Liberation Sans")),
                    )
                    .color(colors.crust),
            );
        if selected {
            mask_el = mask_el.child(
                row()
                    .absolute(
                        w - s::MASK_HANDLE_SIZE / 2.0,
                        -s::MASK_HANDLE_SIZE / 2.0,
                    )
                    .size(s::MASK_HANDLE_SIZE, s::MASK_HANDLE_SIZE)
                    .center()
                    .radius(s::MASK_HANDLE_SIZE / 2.0)
                    .fill(colors.crust)
                    .border(1.5, colors.peach)
                    .role("button")
                    .label("Remove mask")
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        s.add.occlusion.remove_mask(number);
                        tx.instant();
                    })
                    .child(components::icon(
                        &icons::X_THIN,
                        10.0,
                        colors.peach,
                    )),
            );
        }
        canvas = canvas.child(mask_el);
        if selected {
            let handle = 10.0;
            for (hx, hy) in
                [(0.0, 0.0), (0.0, h - handle), (w - handle, h - handle)]
            {
                canvas = canvas.child(
                    el().absolute(x + hx - handle / 2.0, y + hy - handle / 2.0)
                        .size(handle, handle)
                        .radius(handle / 2.0)
                        .fill(colors.peach),
                );
            }
        }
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
    let canvas_el = if wide {
        canvas.grow(1.0)
    } else {
        canvas.w_full()
    };

    let mut modes = col()
        .gap(s::OCCLUSION_LABEL_GAP)
        .child(text("Mode").font(s::field_label()).color(colors.subtext));
    for (mode, title, caption) in [
        (
            OcclusionMode::HideAllGuessOne,
            "Hide all, guess one",
            "Every mask shows; one is revealed per card",
        ),
        (
            OcclusionMode::HideOneGuessOne,
            "Hide one, guess one",
            "Only the mask being tested is shown",
        ),
    ] {
        let selected = images.mode == mode;
        let title_color = if selected { colors.mauve } else { colors.text };
        // Narrow enough to wrap "per card" without editing the caption string.
        let caption_width = if mode == OcclusionMode::HideAllGuessOne {
            225.0
        } else {
            s::SIDE_W - 2.0 * s::MODE_PAD_X
        };
        modes = modes.child(
            col()
                .key(format!(
                    "io-mode-{}",
                    if mode.hides_inactive() {
                        "hide-one"
                    } else {
                        "hide-all"
                    }
                ))
                .min_h(s::MODE_MIN_H)
                .gap(2.0)
                .px(s::MODE_PAD_X)
                .py(s::MODE_PAD_Y)
                .radius(12.0)
                .border(
                    1.0,
                    if selected {
                        colors.mauve
                    } else {
                        colors.surface0
                    },
                )
                .fill(if selected {
                    theme::alpha(colors.mauve, 0.12)
                } else {
                    colors.mantle
                })
                .role("radio")
                .checked(selected)
                .label(title)
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    s.add.occlusion.mode = mode;
                    tx.instant();
                })
                .child(text(title).font(s::mode_title()).color(title_color))
                .child(
                    text(caption)
                        .font(s::mode_caption())
                        .color(colors.subtext)
                        .wrap()
                        .w(caption_width)
                        .min_w(0.0),
                ),
        );
    }
    let mut side = col().key("io-side").gap(s::LOWER_GAP);
    side = if wide {
        side.w(s::SIDE_W).min_w(0.0)
    } else {
        side.w_full()
    };
    side = side.child(modes);

    let grid = if wide {
        row()
            .w_full()
            .gap(s::LOWER_GAP)
            .child(canvas_el)
            .child(side)
    } else {
        col()
            .w_full()
            .gap(s::LOWER_GAP)
            .child(canvas_el)
            .child(side)
    };
    editor = editor.child(grid.key("io-grid"));
    if let Some(error) = state.add.errors.get("occlusion") {
        editor = editor.child(validation(error, colors).mt(s::LOWER_GAP));
    }
    if let Some(error) = state.add.errors.get("masks") {
        editor = editor.child(validation(error, colors).mt(s::LOWER_GAP));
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rune::{Cx, El, Env, Runtime, col};

    use crate::app::Launch;

    use super::{AppState, occlusion_editor, theme};

    fn editor_view(state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let kit = state.kit();
        let style = theme::Style::new(colors, state.theme());
        col()
            .w(320.0)
            .padding(16.0)
            .child(occlusion_editor(state, &kit, style, colors))
    }

    fn by_key(rt: &Runtime<AppState>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .expect("element")
    }

    #[test]
    fn image_button_wraps_inside_the_editor_at_320() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let store = ranki_storage::Collection::create(&path).expect("create");
        let mut state = AppState::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        state.width = 320.0;
        let mut rt = Runtime::new(
            state,
            editor_view,
            (320.0, 568.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);

        let editor = by_key(&rt, "io-editor");
        let add = by_key(&rt, "io-add-mask");
        let image = by_key(&rt, "io-image-button");
        assert!(
            image.rect[0] + image.rect[2] <= editor.rect[0] + editor.rect[2]
        );
        assert!(image.rect[1] >= add.rect[1] + add.rect[3]);
    }
}
