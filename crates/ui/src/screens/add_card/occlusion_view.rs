use ranki_model::image_occlusion::ShapeKind;
use ranki_model::occlusion::NormalizedRect;
use ranki_model::occlusion::OcclusionMask;
use rune::{
    Align, Color, Drag, El, LineCap, Phase, PointerButton, Shape, SurfaceFit,
    TextCase, TextStyle, Tx, canvas_with, col, el, row, text,
};
use rune_kit as kit;

use crate::card_view::{media_path, picture_size as header_size};
use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Palette},
};

use super::occlusion::{CanvasPointer, upload_image};
use super::style as s;
use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;

const OCCLUSION_HEIGHT: f32 = s::CANVAS_MIN_H - 2.0 * s::CANVAS_PAD.px();

fn toggle_image(state: &mut AppState, tx: &mut Tx) {
    if state.add.occlusion.image.is_some() {
        state.add.occlusion.clear();
        tx.instant();
    } else {
        upload_image(tx);
    }
}

fn update_canvas(state: &mut AppState, rect: [f32; 4]) {
    let size = (
        (rect[2] - 2.0 * s::CANVAS_PAD.px()).max(0.0),
        (rect[3] - 2.0 * s::CANVAS_PAD.px()).max(0.0),
    );
    if state.add.occlusion.canvas != size {
        state.add.occlusion.canvas = size;
    }
}

fn picture_size(state: &AppState, name: &str) -> Option<(f32, f32)> {
    let path = media_path(&state.options.paths.media_dir, name)?;
    let decoded = state.images.as_ref().and_then(|cache| {
        cache.file(&path, OCCLUSION_HEIGHT, 1.0).intrinsic_size()
    });
    if let Some([width, height]) = decoded {
        return Some((width, height));
    }
    let side = |value: u32| f32::from(u16::try_from(value).unwrap_or(u16::MAX));
    header_size(&path).map(|(width, height)| (side(width), side(height)))
}

const fn shape_name(shape: ShapeKind) -> &'static str {
    match shape {
        ShapeKind::Rect => "Rectangle",
        ShapeKind::Ellipse => "Ellipse",
        ShapeKind::Polygon => "Polygon",
        ShapeKind::Text => "Text",
    }
}

#[derive(Clone, Copy)]
enum HeaderButtonKind {
    AddMask,
    Image { remove: bool },
}

impl HeaderButtonKind {
    const fn tone(self) -> components::Tone {
        match self {
            Self::AddMask => components::Tone::Primary,
            Self::Image { .. } => components::Tone::Neutral,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::AddMask => "Add mask",
            Self::Image { remove: true } => "Remove image",
            Self::Image { remove: false } => "Upload image",
        }
    }

    const fn font(self) -> TextStyle {
        match self {
            Self::AddMask => s::font(14.0, 600.0),
            Self::Image { .. } => s::font(14.0, 500.0),
        }
    }
}

fn header_button(style: theme::Style, kind: HeaderButtonKind) -> El {
    let shades = components::shades(kind.tone(), style);
    components::interaction(
        shades,
        row()
            .role("button")
            .label(kind.label())
            .h(44.0)
            .pad_x(Space::units(5))
            .gap_by(Space::GROUP)
            .items_center()
            .justify_center()
            .rounded(theme::Rounding::Control)
            .fill(shades.fill)
            .cursor(rune::Cursor::Pointer)
            .child(text(kind.label()).font(kind.font()).color(shades.ink)),
    )
}

#[derive(Clone, Copy)]
struct CanvasGeometry {
    fitted: NormalizedRect,
    cw: f32,
    ch: f32,
}

impl CanvasGeometry {
    fn position(self, rect: NormalizedRect) -> (f32, f32, f32, f32) {
        (
            s::CANVAS_PAD.px()
                + self.fitted.left * self.cw
                + rect.left * self.fitted.width * self.cw,
            s::CANVAS_PAD.px()
                + self.fitted.top * self.ch
                + rect.top * self.fitted.height * self.ch,
            rect.width * self.fitted.width * self.cw,
            rect.height * self.fitted.height * self.ch,
        )
    }

    fn clamp(self, point: (f32, f32), size: (f32, f32)) -> (f32, f32) {
        let pad = 2.0 * s::CANVAS_PAD.px();
        (
            point.0.clamp(0.0, (self.cw + pad - size.0).max(0.0)),
            point.1.clamp(0.0, (self.ch + pad - size.1).max(0.0)),
        )
    }
}

pub(super) fn occlusion_editor(state: &AppState) -> El {
    OcclusionEditor::new(state).build()
}

struct OcclusionEditor<'a> {
    state: &'a AppState,
    kit: kit::Kit,
    style: theme::Style,
    colors: Palette,
    wide: bool,
}

impl<'a> OcclusionEditor<'a> {
    fn new(state: &'a AppState) -> Self {
        let style = theme::Style::new(state.colors(), state.theme());
        let nav_width = crate::nav_width(&state.nav, state);
        let content_width = theme::page_width(state.width, nav_width);
        let wide = !theme::is_mobile_width(state.width)
            && content_width >= s::NARROW_WIDTH;
        Self {
            state,
            kit: state.kit(),
            style,
            colors: style.colors,
            wide,
        }
    }

    const fn images(&self) -> &'a super::occlusion::Occlusion {
        &self.state.add.occlusion
    }

    fn geometry(&self, natural: Option<(f32, f32)>) -> CanvasGeometry {
        let images = self.images();
        CanvasGeometry {
            fitted: images.image_rect(natural),
            cw: images.canvas.0,
            ch: images.canvas.1,
        }
    }

    fn build(&self) -> El {
        let mut editor = col()
            .key("io-editor")
            .w_full()
            .gap_by(Space::NONE)
            .pad_x(s::CARD_PAD_X)
            .pad_y(s::CARD_PAD_Y)
            .rounded(theme::Rounding::Panel)
            .rim(self.colors.surface0)
            .fill(self.colors.base)
            .child(self.header());
        let canvas = self.canvas();
        let side = self.side();
        let grid = if self.wide {
            row()
                .w_full()
                .gap_by(s::LOWER_GAP)
                .child(canvas.grow(1.0))
                .child(side)
        } else {
            col()
                .w_full()
                .gap_by(s::LOWER_GAP)
                .child(canvas.w_full())
                .child(side)
        };
        editor = editor.child(grid.key("io-grid"));
        editor
    }

    fn header(&self) -> El {
        let colors = self.colors;
        let style = self.style;
        let images = self.images();
        let add_mask = header_button(style, HeaderButtonKind::AddMask)
            .key("io-add-mask")
            .children((!theme::is_mobile_width(self.state.width)).then(|| {
                super::markup::accent_keycap(colors, "Ctrl+M")
                    .key("io-add-mask-keycap")
            }))
            .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                s.add.occlusion.add_mask();
                s.add.errors.remove("masks");
                tx.instant();
            });
        let mut image_button = header_button(
            style,
            HeaderButtonKind::Image {
                remove: images.image.is_some(),
            },
        )
        .key("io-image-button")
        .fill(Color::TRANSPARENT)
        .rim(colors.surface0)
        .on_press_tx(|s: &mut AppState, tx: &mut Tx| toggle_image(s, tx));
        if images.image.is_some() {
            image_button =
                image_button.tip("Remove the image and every mask on it.");
        }
        row()
            .key("io-header")
            .w_full()
            .gap_by(Space::RELATED)
            .items_center()
            .flex_wrap()
            .margin_b(s::OCCLUSION_HEADER_MB)
            .child(
                text("Occlusion editor")
                    .font(s::occlusion_heading())
                    .text_case(TextCase::Uppercase)
                    .color(colors.subtext),
            )
            .child(el().grow(1.0))
            .child(self.header_buttons(add_mask, image_button))
    }

    fn header_buttons(&self, add_mask: El, image_button: El) -> El {
        let buttons = row()
            .gap_by(Space::GROUP)
            .child(add_mask)
            .child(image_button);
        if self.wide {
            buttons
        } else {
            buttons.flex_wrap().w_full().min_w(0.0).justify_end()
        }
    }

    fn canvas(&self) -> El {
        let colors = self.colors;
        let mut canvas = row()
            .key("io-canvas")
            .w_full()
            .min_w(0.0)
            .min_h(s::CANVAS_MIN_H)
            .pad(s::CANVAS_PAD)
            .items_center()
            .justify_center()
            .rounded(theme::Rounding::Panel)
            .clipped(theme::Rounding::Panel)
            .rim(colors.surface0)
            .fill(colors.crust)
            .pointer_buttons([PointerButton::Secondary])
            .touch_drags_at_once()
            .on_layout_tx(|s: &mut AppState, rect, _| update_canvas(s, rect))
            .on_drag(handle_drag);
        canvas = self.canvas_contents(canvas);
        canvas
    }

    fn canvas_contents(&self, mut canvas: El) -> El {
        let colors = self.colors;
        let images = self.images();
        let natural = images
            .image
            .as_deref()
            .and_then(|name| picture_size(self.state, name));
        if let Some(name) = images.image.as_deref() {
            canvas = self.with_image(canvas, name);
        } else {
            canvas = canvas.child(
                text("Upload an image, then drag to draw masks")
                    .font(theme::text_style(13.0, 400.0))
                    .color(colors.overlay),
            );
        }
        let geometry = self.geometry(natural);
        for number in 0..images.masks.len() {
            canvas = canvas.child(self.mask_element(number, geometry));
        }
        let labelled = (0..images.masks.len()).filter(|&number| {
            images
                .masks
                .get(number)
                .is_some_and(|mask| mask.shape != ShapeKind::Text)
        });
        for number in labelled {
            canvas = canvas.child(self.mask_label(number, geometry));
        }
        if let Some(number) = images
            .selected
            .filter(|&number| images.masks.get(number).is_some())
        {
            canvas = canvas.child(self.remove_handle(number, geometry));
        }
        if let Some(rect) = images.drag_rect() {
            let (x, y, w, h) = geometry.position(rect);
            canvas = canvas.child(
                el().key("io-mask-draw")
                    .absolute(x, y)
                    .size(w, h)
                    .rim(colors.mauve)
                    .border_dash(4.0, 3.0),
            );
        }
        canvas
    }

    fn with_image(&self, canvas: El, name: &str) -> El {
        let Some((path, cache)) =
            media_path(&self.state.options.paths.media_dir, name)
                .zip(self.state.images.as_ref())
        else {
            return canvas;
        };
        let image = cache.file(path, OCCLUSION_HEIGHT, 1.0);
        canvas.child(
            el().key("io-image")
                .w_full()
                .h(OCCLUSION_HEIGHT)
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
        )
    }

    fn mask_element(&self, number: usize, geometry: CanvasGeometry) -> El {
        let colors = self.colors;
        let images = self.images();
        let Some(mask) = images.masks.get(number) else {
            return el();
        };
        let (x, y, w, h) = geometry.position(mask.rect);
        let outline = if images.selected == Some(number) {
            colors.peach
        } else {
            colors.mauve
        };
        let mask_box = MaskBox {
            number,
            key: format!("io-mask-{number}"),
            x,
            y,
            w,
            h,
            mask,
            outline,
        };
        match mask.shape {
            ShapeKind::Text => Self::text_mask(&mask_box, geometry),
            ShapeKind::Polygon if mask.points.len() >= 3 => {
                self.polygon_mask(&mask_box)
            }
            ShapeKind::Rect | ShapeKind::Ellipse | ShapeKind::Polygon => {
                self.shape_mask(&mask_box)
            }
        }
    }

    fn mask_label(&self, number: usize, geometry: CanvasGeometry) -> El {
        const LABEL_WIDTH: f32 = 44.0;
        const LABEL_HEIGHT: f32 = 22.0;
        let Some(mask) = self.images().masks.get(number) else {
            return el();
        };
        let (x, y, w, h) = geometry.position(mask.rect);
        let (left, top) = geometry.clamp(
            (
                x + w / 2.0 - LABEL_WIDTH / 2.0,
                y + h / 2.0 - LABEL_HEIGHT / 2.0,
            ),
            (LABEL_WIDTH, LABEL_HEIGHT),
        );
        row()
            .key(format!("io-mask-label-{number}"))
            .absolute(left, top)
            .size(LABEL_WIDTH, LABEL_HEIGHT)
            .center()
            .inert()
            .child(
                text(format!("c{}", mask.ordinal))
                    .w_full()
                    .truncate()
                    .align(Align::Center)
                    .font(s::font(14.0, 700.0))
                    .color(self.colors.crust),
            )
    }

    fn text_mask(mask_box: &MaskBox<'_>, geometry: CanvasGeometry) -> El {
        let pad = Space::GROUP.px();
        let size =
            (mask_box.mask.font_size * geometry.fitted.height * geometry.ch)
                .max(8.0);
        let extent = TextExtent {
            number: mask_box.number,
            width: geometry.fitted.width * geometry.cw,
            height: geometry.fitted.height * geometry.ch,
        };
        row()
            .key(mask_box.key.clone())
            .absolute(mask_box.x - pad, mask_box.y - pad)
            .pad(Space::GROUP)
            .fill(Color::WHITE)
            .border(theme::OVERLAY_BORDER_WIDTH, mask_box.outline)
            .tip(format!(
                "Answer {} hides behind every mask marked c{}.",
                mask_box.mask.ordinal, mask_box.mask.ordinal
            ))
            .child(
                text(mask_box.mask.text.clone())
                    .font(s::font(size, 400.0))
                    .color(Color::BLACK)
                    .on_layout_tx(move |s: &mut AppState, rect, tx| {
                        resize_text_mask(
                            s,
                            &TextMeasurement { rect, extent },
                            tx,
                        );
                    }),
            )
    }

    fn polygon_mask(&self, mask_box: &MaskBox<'_>) -> El {
        let colors = self.colors;
        let mask = mask_box.mask;
        let points = mask
            .points
            .iter()
            .map(|(px, py)| {
                [
                    (px - mask.rect.left) / mask.rect.width.max(0.001)
                        * mask_box.w,
                    (py - mask.rect.top) / mask.rect.height.max(0.001)
                        * mask_box.h,
                ]
            })
            .collect::<Vec<_>>();
        let fill = theme::alpha(colors.mauve, 0.88);
        let shape = Shape::new().fill(points.clone(), fill).stroke_with(
            points,
            true,
            theme::OVERLAY_BORDER_WIDTH,
            LineCap::Butt,
            mask_box.outline,
        );
        el().key(mask_box.key.clone())
            .absolute(mask_box.x, mask_box.y)
            .size(mask_box.w.max(1.0), mask_box.h.max(1.0))
            .tip(format!(
                "Answer {} hides behind every mask marked c{}.",
                mask.ordinal, mask.ordinal
            ))
            .child(canvas_with(move |_, _| shape.clone()).pin(
                Some(0.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ))
    }

    fn shape_mask(&self, mask_box: &MaskBox<'_>) -> El {
        let colors = self.colors;
        let mask = mask_box.mask;
        el().key(mask_box.key.clone())
            .absolute(mask_box.x, mask_box.y)
            .size(mask_box.w.max(1.0), mask_box.h.max(1.0))
            .rounded(if mask.shape == ShapeKind::Ellipse {
                theme::Rounding::Pill
            } else {
                theme::Rounding::Chip
            })
            .fill(theme::alpha(colors.mauve, 0.88))
            .border(theme::OVERLAY_BORDER_WIDTH, mask_box.outline)
            .tip(format!(
                "Answer {} hides behind every mask marked c{}.",
                mask.ordinal, mask.ordinal
            ))
    }

    fn remove_handle(&self, number: usize, geometry: CanvasGeometry) -> El {
        let colors = self.colors;
        let Some(mask) = self.images().masks.get(number) else {
            return el();
        };
        let (x, y, w, _) = geometry.position(mask.rect);
        let hit = s::MASK_HIT_SIZE;
        let (x0, y0) = if mask.shape.is_label() {
            let pad = Space::GROUP.px();
            (x + w + pad - hit / 2.0, y - pad - hit / 2.0)
        } else {
            let hit_pad = (hit - s::MASK_HANDLE_SIZE) / 2.0;
            (
                x + (w - s::MASK_HANDLE_SIZE).max(0.0) - hit_pad,
                y + Space::INLINE.px() * 0.5 - hit_pad,
            )
        };
        let (left, top) = geometry.clamp((x0, y0), (hit, hit));
        row()
            .key("io-mask-remove")
            .absolute(left, top)
            .size(hit, hit)
            .center()
            .role("button")
            .label("Remove mask")
            .tip("Remove mask")
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.add.occlusion.remove_mask(number);
                tx.instant();
            })
            .child(
                row()
                    .size(s::MASK_HANDLE_SIZE, s::MASK_HANDLE_SIZE)
                    .center()
                    .rounded(theme::Rounding::Pill)
                    .fill(colors.crust)
                    .rim(colors.peach)
                    .child(components::icon(
                        &icons::X_THIN,
                        10.0,
                        colors.peach,
                    )),
            )
    }

    fn side(&self) -> El {
        let images = self.images();
        let mut side = col()
            .key("io-side")
            .gap_by(s::LOWER_GAP)
            .child(self.modes());
        side = if self.wide {
            side.w(s::SIDE_W).min_w(0.0)
        } else {
            side.w_full()
        };
        let Some(mask) =
            images.selected.and_then(|index| images.masks.get(index))
        else {
            return side;
        };
        side = side.child(self.shape_picker(mask));
        if mask.shape.is_label() {
            side = side.child(self.label_field());
        }
        side
    }

    fn modes(&self) -> El {
        let colors = self.colors;
        let images = self.images();
        let mut modes = col()
            .gap_by(s::OCCLUSION_LABEL_GAP)
            .child(text("Mode").font(s::field_label()).color(colors.subtext));
        for (hide_all, title) in [
            (true, "Hide all, guess one"),
            (false, "Hide one, guess one"),
        ] {
            let selected = images.hide_all == hide_all;
            modes = modes.child(mode_button(ModeButton {
                colors,
                hide_all,
                title,
                selected,
            }));
        }
        modes
    }

    fn shape_picker(&self, mask: &OcclusionMask) -> El {
        let colors = self.colors;
        col()
            .key("io-shape")
            .gap_by(s::OCCLUSION_LABEL_GAP)
            .child(text("Shape").font(s::field_label()).color(colors.subtext))
            .child(
                el().w_full()
                    .equal_columns(2)
                    .gap_by(Space::GROUP)
                    .children(
                        [
                            ShapeKind::Rect,
                            ShapeKind::Ellipse,
                            ShapeKind::Polygon,
                            ShapeKind::Text,
                        ]
                        .into_iter()
                        .map(|shape| self.shape_choice(shape, mask)),
                    ),
            )
    }

    fn shape_choice(&self, shape: ShapeKind, mask: &OcclusionMask) -> El {
        let colors = self.colors;
        let chosen = mask.shape == shape;
        row()
            .key(format!("io-shape-{}", shape.as_str()))
            .w_full()
            .h(32.0)
            .items_center()
            .justify_center()
            .pad_x(Space::RELATED)
            .rounded(theme::Rounding::Chip)
            .rim(if chosen {
                colors.mauve
            } else {
                colors.surface0
            })
            .fill(if chosen {
                theme::alpha(colors.mauve, 0.12)
            } else {
                colors.mantle
            })
            .role("radio")
            .checked(chosen)
            .label(shape_name(shape))
            .cursor(rune::Cursor::Pointer)
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.add.occlusion.set_shape(shape);
                s.add.errors.remove("masks");
                tx.instant();
            })
            .child(
                text(shape_name(shape))
                    .font(s::font(13.0, 600.0))
                    .color(if chosen { colors.mauve } else { colors.text }),
            )
    }

    fn label_field(&self) -> El {
        let kit = &self.kit;
        components::text_field(
            kit::Field::new()
                .label("Label")
                .control(
                    kit::TextInput::new(&self.images().label)
                        .label("Label")
                        .placeholder("Label text")
                        .width(None)
                        .on_edit(|s: &mut AppState| &mut s.add.occlusion.label)
                        .on_change(|s: &mut AppState, _| {
                            s.add.occlusion.label_changed();
                            s.add.errors.remove("masks");
                        })
                        .build(kit)
                        .key("io-label-input")
                        .w_full()
                        .min_w(0.0),
                )
                .build(kit),
        )
        .key("io-label")
        .w_full()
    }
}

struct MaskBox<'a> {
    number: usize,
    key: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    mask: &'a OcclusionMask,
    outline: Color,
}

#[derive(Clone, Copy)]
struct TextExtent {
    number: usize,
    width: f32,
    height: f32,
}

#[derive(Clone, Copy)]
struct ModeButton {
    colors: Palette,
    hide_all: bool,
    title: &'static str,
    selected: bool,
}

fn mode_button(spec: ModeButton) -> El {
    let colors = spec.colors;
    let hide_all = spec.hide_all;
    let title = spec.title;
    let selected = spec.selected;
    let title_color = if selected { colors.mauve } else { colors.text };
    col()
        .key(format!(
            "io-mode-{}",
            if hide_all { "hide-all" } else { "hide-one" }
        ))
        .min_h(s::MODE_MIN_H)
        .pad_x(s::MODE_PAD_X)
        .pad_y(s::MODE_PAD_Y)
        .justify_center()
        .rounded(theme::Rounding::Control)
        .rim(if selected {
            colors.mauve
        } else {
            colors.surface0
        })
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
            s.add.occlusion.hide_all = hide_all;
            tx.instant();
        })
        .child(text(title).font(s::mode_title()).color(title_color))
}

struct TextMeasurement {
    rect: [f32; 4],
    extent: TextExtent,
}

fn resize_text_mask(
    state: &mut AppState,
    input: &TextMeasurement,
    tx: &mut Tx,
) {
    let TextMeasurement { rect, extent } = *input;
    if extent.width <= 0.0 || extent.height <= 0.0 {
        return;
    }
    let measured = (rect[2] / extent.width, rect[3] / extent.height);
    let Some(mask) = state.add.occlusion.masks.get_mut(extent.number) else {
        return;
    };
    if (mask.rect.width - measured.0).abs() > 0.0005
        || (mask.rect.height - measured.1).abs() > 0.0005
    {
        mask.rect.width = measured.0;
        mask.rect.height = measured.1;
        tx.instant();
    }
}

fn handle_drag(state: &mut AppState, drag: &mut Drag, tx: &mut Tx) {
    let canvas_size = state.add.occlusion.canvas;
    let natural = state
        .add
        .occlusion
        .image
        .as_deref()
        .and_then(|name| picture_size(state, name));
    let view = CanvasPointer {
        local: (drag.x - s::CANVAS_PAD.px(), drag.y - s::CANVAS_PAD.px()),
        canvas: canvas_size,
        size: natural,
    };
    let moved = match drag.phase {
        Phase::Down => state.add.occlusion.press(view, tx.button()),
        Phase::Move => state.add.occlusion.drag_to(view),
        Phase::Up if !drag.cancelled() => state.add.occlusion.finish(),
        Phase::Up => state.add.occlusion.drag.take().is_some(),
    };
    if moved {
        state.add.errors.remove("masks");
        tx.instant();
    }
}
