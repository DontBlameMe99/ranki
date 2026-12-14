use crate::theme::Pad;
use crate::theme::Space;
use rune::{Color, Cursor, El, Icon, TextStyle, el, row, text};

use crate::theme::{Bordered, Palette, Rounding, Style, alpha, keycap_ink};
use crate::tip::Tip;

use super::tone::{Tone, interaction, shades};

#[expect(
    clippy::too_many_arguments,
    reason = "the box takes its fill, ink, weight, and label separately"
)]
fn keycap_box(
    fill: Color,
    ink: Color,
    weight: f32,
    label: impl Into<String>,
) -> El {
    row()
        .pad_x(Space::GROUP)
        .pad_y(Space::INLINE)
        .rounded(Rounding::Chip)
        .fill(fill)
        .color(ink)
        .font(TextStyle::new(11.0, weight))
        .child(text(label).color(ink))
}

#[must_use]
pub fn keycap(
    colors: Palette,
    on_accent: bool,
    label: impl Into<String>,
) -> El {
    let (ink, fill) = if on_accent {
        (colors.crust, alpha(colors.crust, 0.18))
    } else {
        (keycap_ink(colors), colors.surface1)
    };
    keycap_box(fill, ink, 600.0, label)
}

#[must_use]
pub fn keycap_tinted(hue: Color, label: impl Into<String>) -> El {
    keycap_box(alpha(hue, 0.2), hue, 400.0, label)
}

#[must_use]
pub fn status_dot(color: Color, margin_right: f32) -> El {
    el().w(8.0)
        .h(8.0)
        .rounded(Rounding::Pill)
        .fill(color)
        .margin_r(Space::nearest(margin_right))
}

#[must_use]
pub fn icon(icon: &'static Icon, size: f32, color: Color) -> El {
    rune::icon(icon, size).color(color)
}

#[must_use]
pub fn icon_tile(hue: Color, glyph: &'static Icon) -> El {
    row()
        .items_center()
        .justify_center()
        .w(36.0)
        .h(36.0)
        .rounded(Rounding::Control)
        .fill(alpha(hue, 0.16))
        .child(icon(glyph, 18.0, hue))
}

pub(crate) const ICON_BUTTON_TARGET: f32 = 44.0;
pub(crate) const ICON_BUTTON_GLYPH: f32 = 18.0;

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an icon control is its style, tone, glyph, and label"
)]
pub fn icon_button<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    icon_button_sized::<S>(
        style,
        tone,
        glyph,
        ICON_BUTTON_TARGET,
        ICON_BUTTON_GLYPH,
        label,
    )
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an icon control is its style, tone, glyph, size, mark, and label"
)]
pub fn icon_button_sized<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    target: f32,
    glyph_size: f32,
    label: impl Into<String>,
) -> El {
    let shades = shades(tone, style);
    let name = label.into();
    interaction::<S>(
        shades,
        el().w(target)
            .h(target)
            .items_center()
            .justify_center()
            .focusable(true)
            .rounded(Rounding::Chip)
            .fill(shades.fill)
            .label(name.clone())
            .tip(name)
            .cursor(Cursor::Pointer)
            .child(icon(glyph, glyph_size, shades.ink)),
    )
}
