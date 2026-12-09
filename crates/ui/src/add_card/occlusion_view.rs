//! Occlusion editor: the draw canvas, its masks, and the mode switch.

use ranki_model::occlusion::{MaskShape, NormalizedRect};
use rune::{
    Drag, El, LineCap, Phase, PointerButton, Shape, SurfaceFit, TextCase,
    TextStyle, Tx, canvas_with, col, el, row, text,
};
use rune_kit as kit;

use crate::card_view::{media_path, picture_size as header_size};
use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered},
};

use super::occlusion::{OcclusionMode, upload_image};
use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;

const OCCLUSION_HEIGHT: f32 = s::CANVAS_MIN_H - 2.0 * s::CANVAS_PAD.px();

/// Pixel size of the picture the masks sit on.
///
/// Masks are fractions of the picture, so its shape has to be known before the
/// first frame draws them. The decoder answers off-thread, and a finished
/// decode reports no layout, so the file header answers until then.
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

/// Name the shape picker shows for a mask kind.
const fn shape_name(shape: MaskShape) -> &'static str {
    match shape {
        MaskShape::Rect => "Rectangle",
        MaskShape::Ellipse => "Ellipse",
        MaskShape::Polygon => "Polygon",
        MaskShape::Text => "Text",
    }
}
#[expect(
    clippy::too_many_arguments,
    reason = "one button owns style, tone, label, and font"
)]
fn header_button(
    style: theme::Style,
    tone: components::Tone,
    label: &'static str,
    font: TextStyle,
) -> El {
    let shades = components::shades(tone, style);
    components::interaction(
        shades,
        row()
            .role("button")
            .label(label)
            .h(44.0)
            .pad_x(Space::units(5))
            .gap_by(Space::GROUP)
            .items_center()
            .justify_center()
            .rounded(theme::Rounding::Control)
            .fill(shades.fill)
            .cursor(rune::Cursor::Pointer)
            .child(text(label).font(font).color(shades.ink)),
    )
}

/// The image, its mask layers, and the hide-one/hide-all switch.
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
    let nav_width = state.nav.width(state);
    let content_width = theme::page_width(state.width, nav_width);
    let wide = !theme::is_mobile_width(state.width)
        && content_width >= s::NARROW_WIDTH;

    let add_font = s::font(14.0, 600.0);
    let add_mask =
        header_button(style, components::Tone::Primary, "Add mask", add_font)
            .key("io-add-mask")
            .children((!theme::is_mobile_width(state.width)).then(|| {
                row()
                    .key("io-add-mask-keycap")
                    .pad_x(Space::GROUP)
                    .pad_y(Space::INLINE)
                    .rounded(theme::Rounding::Chip)
                    .fill(theme::alpha(colors.crust, 0.18))
                    .child(text("Ctrl+M").font(s::keycap()).color(colors.crust))
            }))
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
    let ghost_font = s::font(14.0, 500.0);
    let image_button = header_button(
        style,
        components::Tone::Neutral,
        image_label,
        ghost_font,
    )
    .key("io-image-button")
    .fill(rune::Color::TRANSPARENT)
    .rim(colors.surface0)
    .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
        if s.add.occlusion.image.is_some() {
            s.add.occlusion.clear();
            tx.instant();
        } else {
            upload_image(tx);
        }
    });
    let mut editor = col()
        .key("io-editor")
        .w_full()
        .gap_by(Space::NONE)
        .pad_x(s::CARD_PAD_X)
        .pad_y(s::CARD_PAD_Y)
        .rounded(theme::Rounding::Panel)
        .rim(colors.surface0)
        .fill(colors.base)
        .child(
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
                .child({
                    let buttons = row()
                        .gap_by(Space::GROUP)
                        .child(add_mask)
                        .child(image_button);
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
        .pad(s::CANVAS_PAD)
        .items_center()
        .justify_center()
        .rounded(theme::Rounding::Panel)
        .clipped(theme::Rounding::Panel)
        .rim(colors.surface0)
        .fill(colors.crust)
        .pointer_buttons([PointerButton::Secondary])
        .touch_drags_at_once()
        .on_layout_tx(|s: &mut AppState, rect, _| {
            let size = (
                (rect[2] - 2.0 * s::CANVAS_PAD.px()).max(0.0),
                (rect[3] - 2.0 * s::CANVAS_PAD.px()).max(0.0),
            );
            if s.add.occlusion.canvas != size {
                s.add.occlusion.canvas = size;
            }
        })
        .on_drag(|s: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            let canvas_size = s.add.occlusion.canvas;
            let natural = s
                .add
                .occlusion
                .image
                .as_deref()
                .and_then(|name| picture_size(s, name));
            let local =
                (drag.x - s::CANVAS_PAD.px(), drag.y - s::CANVAS_PAD.px());
            let moved = match drag.phase {
                Phase::Down => s.add.occlusion.press(
                    local,
                    canvas_size,
                    natural,
                    tx.button(),
                ),
                Phase::Move => {
                    s.add.occlusion.drag_to(local, canvas_size, natural)
                }
                Phase::Up if !drag.cancelled() => s.add.occlusion.finish(),
                Phase::Up => s.add.occlusion.drag.take().is_some(),
            };
            if moved {
                s.add.errors.remove("masks");
                tx.instant();
            }
        });
    let natural = images
        .image
        .as_deref()
        .and_then(|name| picture_size(state, name));
    if let Some(name) = images.image.as_deref() {
        if let Some((path, cache)) =
            media_path(&state.options.paths.media_dir, name)
                .zip(state.images.as_ref())
        {
            let image = cache.file(path, OCCLUSION_HEIGHT, 1.0);
            canvas = canvas.child(
                el().key("io-image")
                    .w_full()
                    .h(OCCLUSION_HEIGHT)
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
    let fitted = images.image_rect(natural);
    let cw = images.canvas.0;
    let ch = images.canvas.1;
    let position = |rect: NormalizedRect| -> (f32, f32, f32, f32) {
        (
            s::CANVAS_PAD.px()
                + fitted.left * cw
                + rect.left * fitted.width * cw,
            s::CANVAS_PAD.px()
                + fitted.top * ch
                + rect.top * fitted.height * ch,
            rect.width * fitted.width * cw,
            rect.height * fitted.height * ch,
        )
    };
    for (number, mask) in images.masks.iter().enumerate() {
        let (x, y, w, h) = position(mask.rect);
        let selected = images.selected == Some(number);
        let outline = if selected { colors.peach } else { colors.mauve };
        let key = format!("io-mask-{number}");
        let mask_el = if mask.shape == MaskShape::Text {
            let size = (mask.font_size * fitted.height * ch).max(8.0);
            text(mask.text.clone())
                .key(key)
                .absolute(x, y)
                .font(s::font(size, 400.0))
                .color(rune::Color::BLACK)
                .fill(rune::Color::WHITE)
                .on_layout_tx(move |s: &mut AppState, rect, tx| {
                    let width = fitted.width * cw;
                    let height = fitted.height * ch;
                    if width <= 0.0 || height <= 0.0 {
                        return;
                    }
                    let measured = (rect[2] / width, rect[3] / height);
                    let Some(mask) = s.add.occlusion.masks.get_mut(number)
                    else {
                        return;
                    };
                    if (mask.rect.width - measured.0).abs() > 0.0005
                        || (mask.rect.height - measured.1).abs() > 0.0005
                    {
                        mask.rect.width = measured.0;
                        mask.rect.height = measured.1;
                        tx.instant();
                    }
                })
        } else if mask.shape == MaskShape::Polygon && mask.points.len() >= 3 {
            let points = mask
                .points
                .iter()
                .map(|(px, py)| {
                    [
                        (px - mask.rect.left) / mask.rect.width.max(0.001) * w,
                        (py - mask.rect.top) / mask.rect.height.max(0.001) * h,
                    ]
                })
                .collect::<Vec<_>>();
            let fill = theme::alpha(colors.mauve, 0.88);
            let shape = Shape::new().fill(points.clone(), fill).stroke_with(
                points,
                true,
                theme::OVERLAY_BORDER_WIDTH,
                LineCap::Butt,
                outline,
            );
            el().key(key)
                .absolute(x, y)
                .size(w.max(1.0), h.max(1.0))
                .child(canvas_with(move |_, _| shape.clone()).pin(
                    Some(0.0),
                    Some(0.0),
                    Some(0.0),
                    Some(0.0),
                ))
        } else {
            col()
                .key(key)
                .absolute(x, y)
                .size(w.max(1.0), h.max(1.0))
                .items_center()
                .justify_center()
                .rounded(if mask.shape == MaskShape::Ellipse {
                    theme::Rounding::Pill
                } else {
                    theme::Rounding::Chip
                })
                .fill(theme::alpha(colors.mauve, 0.88))
                .border(theme::OVERLAY_BORDER_WIDTH, outline)
                .child(
                    text(format!("c{}", mask.ordinal))
                        .font(s::font(14.0, 700.0))
                        .color(colors.crust),
                )
        };
        canvas = canvas.child(mask_el);
        // A label's outline is drawn beside it: a child would shrink the text
        // element to the child's size and clip the glyphs.
        if selected && mask.shape == MaskShape::Text {
            canvas = canvas.child(
                el().key("io-label-outline")
                    .absolute(x, y)
                    .size(w.max(1.0), h.max(1.0))
                    .border(theme::OVERLAY_BORDER_WIDTH, outline),
            );
        }
        if mask.shape == MaskShape::Polygon && mask.points.len() >= 3 {
            canvas = canvas.child(
                text(format!("c{}", mask.ordinal))
                    .key(format!("io-mask-label-{number}"))
                    .absolute(x + w / 2.0 - 8.0, y + h / 2.0 - 8.0)
                    .font(s::font(14.0, 700.0))
                    .color(colors.crust),
            );
        }
        if selected {
            // A label's box is its glyphs, so its remove button sits beside the
            // box instead of covering the last letters.
            let handle_y = if mask.shape.is_label() {
                let gap = Space::INLINE.px();
                if y >= s::MASK_HANDLE_SIZE + gap {
                    y - s::MASK_HANDLE_SIZE - gap
                } else {
                    y + h + gap
                }
            } else {
                y + Space::INLINE.px() * 0.5
            };
            canvas = canvas.child(
                row()
                    .key("io-mask-remove")
                    .absolute(x + (w - s::MASK_HANDLE_SIZE).max(0.0), handle_y)
                    .size(s::MASK_HANDLE_SIZE, s::MASK_HANDLE_SIZE)
                    .center()
                    .rounded(theme::Rounding::Pill)
                    .fill(colors.crust)
                    .rim(colors.peach)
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
    }
    if let Some(rect) = images.drag_rect() {
        let (x, y, w, h) = position(rect);
        canvas = canvas.child(
            el().key("io-mask-draw")
                .absolute(x, y)
                .size(w, h)
                .rim(colors.mauve)
                .border_dash(4.0, 3.0),
        );
    }
    let canvas_el = if wide {
        canvas.grow(1.0)
    } else {
        canvas.w_full()
    };

    let mut modes = col()
        .gap_by(s::OCCLUSION_LABEL_GAP)
        .child(text("Mode").font(s::field_label()).color(colors.subtext));
    for (mode, title) in [
        (OcclusionMode::HideAllGuessOne, "Hide all, guess one"),
        (OcclusionMode::HideOneGuessOne, "Hide one, guess one"),
    ] {
        let selected = images.mode == mode;
        let title_color = if selected { colors.mauve } else { colors.text };
        modes = modes.child(
            col()
                .key(format!(
                    "io-mode-{}",
                    if mode.hides_all() {
                        "hide-all"
                    } else {
                        "hide-one"
                    }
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
                    s.add.occlusion.mode = mode;
                    tx.instant();
                })
                .child(text(title).font(s::mode_title()).color(title_color)),
        );
    }
    let mut side = col().key("io-side").gap_by(s::LOWER_GAP);
    side = if wide {
        side.w(s::SIDE_W).min_w(0.0)
    } else {
        side.w_full()
    };
    side = side.child(modes);
    if let Some(mask) =
        images.selected.and_then(|index| images.masks.get(index))
    {
        let picker = col()
            .key("io-shape")
            .gap_by(s::OCCLUSION_LABEL_GAP)
            .child(text("Shape").font(s::field_label()).color(colors.subtext))
            .child(
                el().w_full()
                    .equal_columns(2)
                    .gap_by(Space::GROUP)
                    .children(
                        [
                            MaskShape::Rect,
                            MaskShape::Ellipse,
                            MaskShape::Polygon,
                            MaskShape::Text,
                        ]
                        .into_iter()
                        .map(|shape| {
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
                                .on_press_tx(
                                    move |s: &mut AppState, tx: &mut Tx| {
                                        s.add.occlusion.set_shape(shape);
                                        s.add.errors.remove("masks");
                                        tx.instant();
                                    },
                                )
                                .child(
                                    text(shape_name(shape))
                                        .font(s::font(13.0, 600.0))
                                        .color(if chosen {
                                            colors.mauve
                                        } else {
                                            colors.text
                                        }),
                                )
                        }),
                    ),
            );
        side = side.child(picker);
        if mask.shape.is_label() {
            side = side.child(
                col()
                    .key("io-label")
                    .gap_by(s::OCCLUSION_LABEL_GAP)
                    .child(
                        text("Label")
                            .font(s::field_label())
                            .color(colors.subtext),
                    )
                    .child(
                        kit::TextInput::new(&images.label)
                            .width(None)
                            .placeholder("Label text")
                            .label("Label text")
                            .text_style(s::font(15.0, 400.0))
                            .on_edit(|s: &mut AppState| {
                                &mut s.add.occlusion.label
                            })
                            .on_change(|s: &mut AppState, _| {
                                s.add.occlusion.label_changed();
                                s.add.errors.remove("masks");
                            })
                            .build(kit)
                            .key("io-label-input")
                            .w_full()
                            .min_w(0.0),
                    ),
            );
        }
    }

    let grid = if wide {
        row()
            .w_full()
            .gap_by(s::LOWER_GAP)
            .child(canvas_el)
            .child(side)
    } else {
        col()
            .w_full()
            .gap_by(s::LOWER_GAP)
            .child(canvas_el)
            .child(side)
    };
    editor = editor.child(grid.key("io-grid"));
    let _ = kit;
    editor
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rune::{Cx, El, Env, Runtime, col};

    use crate::app::Launch;

    use crate::add_card::occlusion::Occlusion;
    use crate::add_card::seed_occlusion_scene;

    use super::{AppState, occlusion_editor, picture_size, theme};
    use crate::theme::Pad;
    use crate::theme::Space;

    fn editor_view(state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let kit = state.kit();
        let style = theme::Style::new(colors, state.theme());
        col()
            .w(320.0)
            .pad(Space::BLOCK)
            .child(occlusion_editor(state, &kit, style, colors))
    }

    fn by_key(rt: &Runtime<AppState>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .expect("element")
    }

    #[test]
    fn header_buttons_stay_inside_the_editor_at_320() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let store = ranki_storage::Collection::create(&path).expect("create");
        let mut state = AppState::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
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
        for key in ["io-add-mask", "io-image-button"] {
            let button = by_key(&rt, key);
            assert!(
                button.rect[0] >= editor.rect[0]
                    && button.rect[0] + button.rect[2]
                        <= editor.rect[0] + editor.rect[2],
                "{key} stays inside the editor"
            );
        }
    }

    /// Masks are fractions of the picture, so the editor has to know its shape.
    /// The decoder answers off-thread, and nothing re-reports a layout once it
    /// is done, so the header answers instead of leaving the masks on the
    /// whole canvas until the next scroll.
    #[test]
    fn the_picture_size_comes_from_the_file_before_the_decoder_answers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let store = ranki_storage::Collection::create(&path).expect("create");
        let mut options = crate::Options::default();
        options.paths.media_dir = dir.path().join("collection.media");
        let mut state = AppState::launch(Launch {
            store: Box::new(store),
            options,
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        seed_occlusion_scene(&mut state);
        // No decoder: only the picture file itself can answer.
        state.images = None;

        let size = {
            let name =
                state.add.occlusion.image.clone().expect("scene picture");
            picture_size(&state, &name)
        };
        assert_eq!(size, Some((720.0, 340.0)), "the header answers");

        let occlusion = Occlusion {
            canvas: (576.0, 358.0),
            ..Occlusion::default()
        };
        assert_eq!(occlusion.image_rect(None).height, 1.0, "no size box");
        assert!(
            occlusion.image_rect(size).height < 0.9,
            "a 720x340 picture is letterboxed in a 576x358 canvas"
        );
    }
}
