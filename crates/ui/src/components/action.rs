//! Action buttons and the keycaps they carry.

use crate::theme::Pad;
use crate::theme::Space;
use rune::{Cursor, El, Icon, TextStyle, row, text};

use crate::theme::{
    BUTTON_HEIGHT, BUTTON_PADDING_X, BUTTON_TEXT_SIZE, Bordered, Palette,
    Rounding, Style,
};

use super::{
    badge::{icon as badge_icon, keycap},
    look::{ButtonTone, interaction, tone_shades},
};

/// A filled action button `label` wide. Attach its handler with `.on_press`.
#[must_use]
pub fn button(style: Style, tone: ButtonTone, label: impl Into<String>) -> El {
    action(style, tone, None, label)
}

/// A filled action button with a leading icon, `label` wide.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a button is its style, tone, icon, and label"
)]
pub fn button_icon(
    style: Style,
    tone: ButtonTone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    action(style, tone, Some(glyph), label)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a button is its style, tone, icon, and label"
)]
fn action(
    style: Style,
    tone: ButtonTone,
    glyph: Option<&'static Icon>,
    label: impl Into<String>,
) -> El {
    let shades = tone_shades(tone, style);
    let mut content = row()
        .items_center()
        .justify_center()
        .gap_by(Space::GROUP)
        .h(BUTTON_HEIGHT)
        .pad_x(BUTTON_PADDING_X)
        .rounded(Rounding::Control)
        .fill(shades.fill)
        .color(shades.ink)
        .font(TextStyle::new(BUTTON_TEXT_SIZE, 600.0))
        .cursor(Cursor::Pointer);
    if let Some(leading) = glyph {
        content = content.child(badge_icon(leading, 18.0, shades.ink));
    }
    interaction(shades, content.child(text(label).color(shades.ink)))
}

/// Keycap tinted for the ink of a button with this tone.
#[must_use]
pub fn button_keycap(
    colors: Palette,
    tone: ButtonTone,
    label: impl Into<String>,
) -> El {
    keycap(colors, tone.uses_accent_ink(), label)
}

/// A dialog action with its key and optional trailing keycap.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a dialog button is its style, tone, key, label, and keycap"
)]
pub fn dialog_button(
    style: Style,
    tone: ButtonTone,
    key: impl Into<String>,
    label: impl Into<String>,
    keycap: Option<&'static str>,
) -> El {
    let action = button(style, tone, label).key(key);
    if let Some(cap) = keycap {
        action.child(button_keycap(style.colors, tone, cap))
    } else {
        action
    }
}
