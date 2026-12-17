use crate::theme::Pad;
use crate::theme::Space;
use rune::{Color, Cursor, El, Icon, TextStyle, el, row, text};

use crate::theme::{Bordered, Palette, Rounding, Style, alpha, keycap_ink};
use crate::tip::Tip;

use super::tone::{Shades, Tone, interaction, shades};

struct Keycap {
    fill: Color,
    ink: Color,
    weight: f32,
}

impl Keycap {
    const fn new(fill: Color, ink: Color, weight: f32) -> Self {
        Self { fill, ink, weight }
    }

    fn render(self, label: impl Into<String>) -> El {
        row()
            .pad_x(Space::GROUP)
            .pad_y(Space::INLINE)
            .rounded(Rounding::Chip)
            .fill(self.fill)
            .color(self.ink)
            .font(TextStyle::new(11.0, self.weight))
            .child(text(label).color(self.ink))
    }
}

#[must_use]
pub fn keycap(
    colors: Palette,
    on_accent: bool,
    label: impl Into<String>,
) -> El {
    let (fill, ink) = if on_accent {
        (alpha(colors.crust, 0.18), colors.crust)
    } else {
        (colors.surface1, keycap_ink(colors))
    };
    Keycap::new(fill, ink, 600.0).render(label)
}

#[must_use]
pub fn keycap_tinted(hue: Color, label: impl Into<String>) -> El {
    Keycap::new(alpha(hue, 0.2), hue, 400.0).render(label)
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

#[derive(Clone, Copy)]
pub struct IconButton {
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    target: f32,
    glyph_size: f32,
}

impl IconButton {
    #[must_use]
    pub const fn new(style: Style, tone: Tone, glyph: &'static Icon) -> Self {
        Self {
            style,
            tone,
            glyph,
            target: ICON_BUTTON_TARGET,
            glyph_size: ICON_BUTTON_GLYPH,
        }
    }

    #[must_use]
    pub const fn sized(mut self, target: f32, glyph_size: f32) -> Self {
        self.target = target;
        self.glyph_size = glyph_size;
        self
    }

    #[must_use]
    pub fn build<S: 'static>(self, label: impl Into<String>) -> El {
        let shades = shades(self.tone, self.style);
        let name = label.into();
        interaction::<S>(shades, self.element(shades, name))
    }

    fn element(self, shades: Shades, name: String) -> El {
        el().w(self.target)
            .h(self.target)
            .items_center()
            .justify_center()
            .focusable(true)
            .rounded(Rounding::Chip)
            .fill(shades.fill)
            .label(name.clone())
            .tip(name)
            .cursor(Cursor::Pointer)
            .child(icon(self.glyph, self.glyph_size, shades.ink))
    }
}
