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

pub struct Button {
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    key: Option<String>,
    keycap: Option<&'static str>,
}

impl Button {
    #[must_use]
    pub const fn new(style: Style, tone: Tone, glyph: &'static Icon) -> Self {
        Self {
            style,
            tone,
            glyph,
            key: None,
            keycap: None,
        }
    }

    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    #[must_use]
    pub const fn keycap(mut self, keycap: Option<&'static str>) -> Self {
        self.keycap = keycap;
        self
    }

    #[must_use]
    pub fn build<S: 'static>(self, label: impl Into<String>) -> El {
        let shades = shades(self.tone, self.style);
        let words = label.into();
        let mut control = interaction::<S>(
            shades,
            boxed(shades.fill, shades.ink)
                .child(badge_icon(self.glyph, GLYPH, shades.ink))
                .child(
                    text(words.clone())
                        .font(TextStyle::new(BUTTON_TEXT_SIZE, 600.0))
                        .color(shades.ink)
                        .min_w(0.0)
                        .truncate()
                        .help_when_truncated(words),
                ),
        );
        if let Some(key) = self.key {
            control = control.key(key);
        }
        if let Some(cap) = self.keycap {
            control =
                control.child(button_keycap(self.style.colors, self.tone, cap));
        }
        control
    }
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

pub struct ToolbarButton {
    style: Style,
    glyph: &'static Icon,
    label: &'static str,
}

impl ToolbarButton {
    #[must_use]
    pub const fn new(
        style: Style,
        glyph: &'static Icon,
        label: &'static str,
    ) -> Self {
        Self {
            style,
            glyph,
            label,
        }
    }

    #[must_use]
    pub fn build<S: 'static>(
        self,
        key: &'static str,
        handler: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> El {
        let colors = self.style.colors;
        let shades = shades(Tone::Ghost, self.style);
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
                .child(badge_icon(self.glyph, GLYPH, colors.text))
                .child(
                    text(self.label)
                        .font(text_style)
                        .color(colors.text)
                        .min_w(0.0)
                        .truncate()
                        .help_when_truncated(self.label),
                )
                .on_press_tx(handler),
        )
    }
}

#[must_use]
pub fn button_keycap(
    colors: Palette,
    tone: Tone,
    label: impl Into<String>,
) -> El {
    keycap(colors, tone.uses_accent_ink(), label)
}
