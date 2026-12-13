use rune::{Cursor, El, Icon, TextStyle, Tx, row, text};

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    self, BUTTON_HEIGHT, BUTTON_PADDING_X, BUTTON_TEXT_SIZE, Bordered, Palette,
    Rounding, Style,
};

use super::{
    badge::{icon as badge_icon, keycap},
    tone::{Tone, interaction, pressable, shades},
};

const GLYPH: f32 = 18.0;

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a button is its style, tone, glyph, and label"
)]
pub fn button<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    let shades = shades(tone, style);
    let words = label.into();
    interaction::<S>(
        shades,
        boxed(shades.fill, shades.ink)
            .child(badge_icon(glyph, GLYPH, shades.ink))
            .child(
                text(words.clone())
                    .font(TextStyle::new(BUTTON_TEXT_SIZE, 600.0))
                    .color(shades.ink)
                    .min_w(0.0)
                    .truncate()
                    .help_when_truncated(words),
            ),
    )
}

fn boxed(fill: rune::Color, ink: rune::Color) -> El {
    row()
        .min_w(0.0)
        .shrink()
        .items_center()
        .justify_center()
        .gap_by(Space::GROUP)
        .focusable(true)
        .h(BUTTON_HEIGHT)
        .pad_x(BUTTON_PADDING_X)
        .rounded(Rounding::Control)
        .fill(fill)
        .color(ink)
        .cursor(Cursor::Pointer)
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a toolbar button is its style, icon, label, key, and handler"
)]
pub fn toolbar_button<S: 'static>(
    style: Style,
    glyph: &'static Icon,
    label: &'static str,
    key: &'static str,
    handler: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let colors = style.colors;
    let shades = shades(Tone::Ghost, style);
    let text_style = theme::text_style(BUTTON_TEXT_SIZE, 500.0);
    pressable::<S>(
        shades,
        row()
            .key(key)
            .min_w(0.0)
            .shrink()
            .h(BUTTON_HEIGHT)
            .items_center()
            .justify_center()
            .gap_by(Space::GROUP)
            .pad_x(Space::units(5))
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .font(text_style)
            .color(colors.text)
            .child(badge_icon(glyph, GLYPH, colors.text))
            .child(
                text(label)
                    .font(text_style)
                    .color(colors.text)
                    .min_w(0.0)
                    .truncate()
                    .help_when_truncated(label),
            )
            .on_press_tx(handler),
    )
}

#[must_use]
pub fn button_keycap(
    colors: Palette,
    tone: Tone,
    label: impl Into<String>,
) -> El {
    keycap(colors, tone.uses_accent_ink(), label)
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a dialog button is its style, tone, key, label, and keycap"
)]
pub fn dialog_button<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    key: impl Into<String>,
    label: impl Into<String>,
    keycap: Option<&'static str>,
) -> El {
    let action = button::<S>(style, tone, glyph, label).key(key);
    if let Some(cap) = keycap {
        action.child(button_keycap(style.colors, tone, cap))
    } else {
        action
    }
}
