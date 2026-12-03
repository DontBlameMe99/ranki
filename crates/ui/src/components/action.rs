//! Action buttons and the keycaps they carry.

use crate::theme::Pad;
use crate::theme::Space;
use rune::{Cursor, El, TextStyle, row, text};

use crate::theme::{
    BUTTON_HEIGHT, BUTTON_PADDING_X, BUTTON_TEXT_SIZE, Bordered, Palette,
    Rounding, Style,
};

use super::{
    badge::keycap,
    look::{ButtonTone, interaction, tone_shades},
};

/// A filled action button `label` wide. Attach its handler with `.on_press`.
#[must_use]
pub fn button(style: Style, tone: ButtonTone, label: impl Into<String>) -> El {
    let shades = tone_shades(tone, style);
    interaction(
        shades,
        row()
            .items_center()
            .justify_center()
            .gap_by(Space::GROUP)
            .h(BUTTON_HEIGHT)
            .pad_x(BUTTON_PADDING_X)
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(BUTTON_TEXT_SIZE, 600.0))
            .cursor(Cursor::Pointer)
            .child(text(label).color(shades.ink)),
    )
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
