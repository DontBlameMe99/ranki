//! Small badges, tinted icons, and icon-only buttons.

use crate::theme::Pad;
use crate::theme::Space;
use rune::{Color, Cursor, El, Icon, TextStyle, el, row, text};

use crate::theme::{Bordered, Palette, Rounding, alpha, keycap_ink};

/// The keycap box: padding, radius, fill, ink, and the label it carries.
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
    keycap_box(fill, ink, 600.0, label)
}

/// Keycap tinted for a rating or status hue.
#[must_use]
pub fn keycap_tinted(hue: Color, label: impl Into<String>) -> El {
    keycap_box(alpha(hue, 0.2), hue, 400.0, label)
}

/// A small status or rating dot with trailing space.
#[must_use]
pub fn status_dot(color: Color, margin_right: f32) -> El {
    el().w(8.0)
        .h(8.0)
        .rounded(Rounding::Pill)
        .fill(color)
        .margin_r(Space::nearest(margin_right))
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
        .rounded(Rounding::Control)
        .fill(alpha(hue, 0.16))
        .child(icon(glyph, 18.0, hue))
}

/// A square icon-only control. Callers supply its key, help, and handler.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an icon control needs its key, glyph, size, ink, and hover color"
)]
pub fn icon_button(
    key: impl Into<String>,
    glyph: &'static Icon,
    target: f32,
    glyph_size: f32,
    ink: Color,
    hover: Color,
) -> El {
    el().key(key)
        .w(target)
        .h(target)
        .items_center()
        .justify_center()
        .rounded(Rounding::Chip)
        .hover_fill(hover)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, glyph_size, ink))
}
