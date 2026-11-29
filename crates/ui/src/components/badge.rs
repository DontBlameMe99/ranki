//! Small badges and tinted icons.

use rune::{Color, El, Icon, TextStyle, el, row, text};

use crate::theme::{Palette, SPACE_GROUP, SPACE_INLINE, alpha, keycap_ink};

/// Small key badge. Mauve fills use crust ink on an 18% crust notch.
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
    row()
        .px(SPACE_GROUP)
        .py(SPACE_INLINE)
        .radius(6.0)
        .fill(fill)
        .color(ink)
        .font(TextStyle::new(11.0, 600.0))
        .child(text(label).color(ink))
}

/// Keycap tinted for a rating or status hue.
#[must_use]
pub fn keycap_tinted(hue: Color, label: impl Into<String>) -> El {
    row()
        .px(SPACE_GROUP)
        .py(SPACE_INLINE)
        .radius(6.0)
        .fill(alpha(hue, 0.2))
        .color(hue)
        .font(TextStyle::new(11.0, 400.0))
        .child(text(label).color(hue))
}

/// A small status or rating dot with trailing space.
#[must_use]
pub fn status_dot(color: Color, margin_right: f32) -> El {
    el().w(8.0).h(8.0).radius(4.0).fill(color).mr(margin_right)
}

/// A Lucide-style icon tinted for its role.
#[must_use]
pub fn icon(icon: &'static Icon, size: f32, color: Color) -> El {
    rune::icon(icon, size).color(color)
}

/// A 36 point tinted tile holding a hue-colored icon.
#[must_use]
pub fn icon_tile(hue: Color, glyph: &'static Icon) -> El {
    row()
        .items_center()
        .justify_center()
        .w(36.0)
        .h(36.0)
        .radius(10.0)
        .fill(alpha(hue, 0.16))
        .child(icon(glyph, 18.0, hue))
}
