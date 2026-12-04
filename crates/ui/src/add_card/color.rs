//! Markup colors: the swatch picker and the span it wraps a selection in.

use crate::components::Tip;
use rune::{Cursor, El, Key, KeyEvent, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Edge, Palette, Rounding},
};

use super::markup::{tool_button, wrap_markup};
use crate::theme::Pad;
use crate::theme::Space;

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

    /// Where this target's button sits in one field's pair of anchors.
    const fn slot(self) -> usize {
        match self {
            Self::Text => 0,
            Self::Background => 1,
        }
    }

    /// The anchor for this target's button in `field`.
    const fn anchor(self, field: usize) -> usize {
        field.saturating_mul(2).saturating_add(self.slot())
    }
}

pub(super) fn color_buttons(colors: Palette, index: usize) -> Vec<El> {
    [
        (
            "Text color",
            "Text color",
            &icons::TEXT_COLOR,
            ColorTarget::Text,
        ),
        (
            "Background",
            "Background color",
            &icons::HIGHLIGHT,
            ColorTarget::Background,
        ),
    ]
    .into_iter()
    .map(|(label, tip, glyph, target)| {
        tool_button(
            colors,
            label,
            tip,
            Some((glyph, 16.0)),
            move |s: &mut AppState, tx: &mut Tx| {
                s.add.color_picker = Some((target, index));
                s.add.color_hex.replace_text(String::new());
                tx.instant();
            },
        )
        .on_layout_tx(move |s: &mut AppState, rect, _| {
            set_color_anchor(s, target.anchor(index), rect);
        })
    })
    .collect()
}

fn set_color_anchor(state: &mut AppState, key: usize, rect: [f32; 4]) {
    let anchors = &mut state.add.color_anchors;
    if anchors.len() <= key {
        anchors.resize(key.saturating_add(1), [0.0; 4]);
    }
    if let Some(anchor) = anchors.get_mut(key) {
        *anchor = rect;
    }
}

/// What one swatch paints the selection with.
fn swatch_help(name: &str, hex: &str, target: ColorTarget) -> String {
    let what = match target {
        ColorTarget::Text => "the text color",
        ColorTarget::Background => "the background color",
    };
    if hex == "inherit" {
        return format!("Default: clears {what} on the selection.");
    }
    format!("{name} ({hex}) as {what} on the selection.")
}

#[expect(
    clippy::too_many_arguments,
    reason = "color, field, and value belong together"
)]
pub(super) fn apply_color(
    state: &mut AppState,
    index: usize,
    target: ColorTarget,
    value: &str,
) {
    let trimmed = value.trim();
    let value = if trimmed.starts_with('#')
        || theme::parse_hex_color(trimmed).is_none()
    {
        trimmed.to_owned()
    } else {
        format!("#{trimmed}")
    };
    let open = format!("<span style=\"{}: {value}\">", target.property());
    wrap_markup(state, index, &open, "</span>");
    state.add.color_picker = None;
}

/// Swatch grid and hex entry for card markup colors.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "swatch grid and hex entry form one picker"
)]
pub(super) fn color_popup(
    state: &AppState,
    kit: &kit::Kit,
    target: ColorTarget,
    index: usize,
    bottom: f32,
) -> El {
    let colors = state.colors();
    let theme = state.theme();
    let mut grid = row().flex_wrap().gap_by(Space::INLINE);
    for (number, swatch) in theme::card_colors(theme).iter().enumerate() {
        let value = swatch.hex.to_owned();
        let tip = swatch_help(swatch.name, swatch.hex, target);
        let preview = row()
            .size(30.0, 30.0)
            .rounded(Rounding::Chip)
            .rim(theme::alpha(colors.text, 0.16))
            .fill(swatch.color.unwrap_or(colors.base));
        grid = grid.child(
            col()
                .key(format!("add-color-{number}"))
                .w(60.0)
                .gap_by(Space::INLINE)
                .items_center()
                .role("button")
                .label(swatch.name)
                .cursor(Cursor::Pointer)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    apply_color(s, index, target, &value);
                    tx.instant();
                })
                .child(preview)
                .child(
                    text(swatch.name)
                        .font(TextStyle::new(10.0, 400.0))
                        .color(colors.subtext),
                )
                .tip(tip),
        );
    }
    let [anchor_x, y, _w, h] = state
        .add
        .color_anchors
        .get(target.anchor(index))
        .copied()
        .unwrap_or_default();
    let width = 300.0;
    let x = anchor_x.min(state.width - width).max(0.0);
    // The bar sits low on a phone, so the picker opens above its button when
    // the space below cannot hold it.
    let below = y + h;
    let top = if below + state.add.color_popup_h <= bottom {
        below
    } else {
        (y - state.add.color_popup_h).max(0.0)
    };
    components::popup(colors, "add-color-popup", x, top, width)
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.color_popup_h = rect[3];
        })
        .pad(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(Rounding::Panel)
        .shadow(4.0, 16.0, colors.crust)
        .child(
            text(target.label())
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text),
        )
        .child(grid)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .pad_t(Space::GROUP)
                .gap_by(Space::INLINE)
                .items_center()
                .rim_on(Edge::Top, colors.surface1)
                .child(
                    kit::TextInput::new(&state.add.color_hex)
                        .width(None)
                        .placeholder("#cba6f7")
                        .label("Hex color")
                        .on_edit(|s: &mut AppState| &mut s.add.color_hex)
                        .on_key(
                            move |s: &mut AppState,
                                  event: &KeyEvent,
                                  tx: &mut Tx| {
                                if matches!(event.key, Key::Enter) {
                                    let value = s.add.color_hex.text.clone();
                                    if theme::parse_hex_color(&value).is_some()
                                    {
                                        apply_color(s, index, target, &value);
                                        tx.instant();
                                    }
                                    true
                                } else {
                                    false
                                }
                            },
                        )
                        .build(kit)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    components::button(
                        theme::Style::new(colors, state.theme()),
                        components::Tone::Primary,
                        &icons::CHECK,
                        "Apply",
                    )
                    .h(theme::COMPACT_BUTTON_HEIGHT)
                    .pad_x(Space::RELATED)
                    .rounded(Rounding::Control)
                    .on_press_tx(
                        move |s: &mut AppState, tx: &mut Tx| {
                            let value = s.add.color_hex.text.clone();
                            if theme::parse_hex_color(&value).is_some() {
                                apply_color(s, index, target, &value);
                                tx.instant();
                            }
                        },
                    ),
                ),
        )
}
