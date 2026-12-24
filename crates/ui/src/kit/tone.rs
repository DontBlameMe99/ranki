use ranki_motion::animations;
use rune::{Color, El};

use crate::pointer;
use crate::theme::{
    Bordered, Palette, Style, accent_hover, accent_press, blend,
    control_border, danger_hover, danger_press,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Neutral,
    Destructive,
    Ghost,
    Outline,
}

impl Tone {
    #[must_use]
    pub const fn uses_accent_ink(self) -> bool {
        matches!(self, Self::Primary | Self::Destructive)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shades {
    pub border: Color,
    pub fill: Color,
    pub ink: Color,
    pub hover: Color,
    pub press: Color,
    pub focus: Color,
}

#[must_use]
pub fn shades(tone: Tone, style: Style) -> Shades {
    let colors = style.colors;
    match tone {
        Tone::Primary => Shades {
            border: Color::TRANSPARENT,
            fill: colors.mauve,
            ink: style.ink(),
            hover: accent_hover(style.theme),
            press: accent_press(style.theme),
            focus: style.ink(),
        },
        Tone::Neutral => neutral(colors),
        Tone::Destructive => Shades {
            border: Color::TRANSPARENT,
            fill: colors.red,
            ink: style.ink(),
            hover: danger_hover(style.theme),
            press: danger_press(style.theme),
            focus: style.ink(),
        },
        Tone::Ghost => Shades {
            border: Color::TRANSPARENT,
            fill: Color::TRANSPARENT,
            ink: colors.text,
            hover: colors.surface0,
            press: colors.surface1,
            focus: colors.mauve,
        },
        Tone::Outline => Shades {
            border: control_border(colors),
            fill: Color::TRANSPARENT,
            ink: colors.text,
            hover: colors.surface0,
            press: colors.surface1,
            focus: colors.mauve,
        },
    }
}

fn neutral(colors: Palette) -> Shades {
    // Latte body text only clears 4.5:1 between surface0 and surface1, so hover stops short of surface1.
    Shades {
        border: control_border(colors),
        fill: colors.surface0,
        ink: colors.text,
        hover: blend(colors.surface0, colors.surface1, 0.5),
        press: blend(colors.surface0, colors.surface1, 0.75),
        focus: colors.mauve,
    }
}

#[must_use]
pub fn interaction<S: 'static>(shades: Shades, element: El) -> El {
    let mut sized = pointer::watch::<S>(element)
        .rim(shades.border)
        .focus_ring(2.0, 2.0, shades.focus)
        .press_fill(pointer::press_fill(shades.hover, shades.press));
    if pointer::hovers() {
        sized = sized.hover_fill(shades.hover);
    }
    let motion = animations();
    let on = pointer::animations();
    motion.press.press_at(motion.hover.hover(sized), on)
}

#[must_use]
pub fn pressable<S: 'static>(shades: Shades, element: El) -> El {
    interaction::<S>(shades, element).cursor(rune::Cursor::Pointer)
}

#[cfg(test)]
mod tests {
    use super::{Tone, shades};
    use crate::theme::{Style, Theme, palette};
    use rune::Color;

    fn contrast(a: Color, b: Color) -> f32 {
        let left = a.luminance();
        let right = b.luminance();
        let high = left.max(right);
        let low = left.min(right);
        (high + 0.05) / (low + 0.05)
    }

    fn styles() -> impl Iterator<Item = (Theme, Style)> {
        [Theme::Amoled, Theme::Dark, Theme::Light]
            .into_iter()
            .map(|theme| (theme, Style::new(palette(theme), theme)))
    }

    #[test]
    #[expect(
        clippy::excessive_nesting,
        reason = "a test walks the tones inside the appearances"
    )]
    fn a_filled_tone_clears_4_5_to_1_for_its_label() {
        for (theme, style) in styles() {
            for tone in [Tone::Primary, Tone::Neutral, Tone::Destructive] {
                let shades = shades(tone, style);
                assert_ne!(
                    shades.fill,
                    Color::TRANSPARENT,
                    "{tone:?} on {theme:?} has no fill"
                );
                let ratio = contrast(shades.ink, shades.fill);
                assert!(ratio >= 4.5, "{tone:?} on {theme:?} reads {ratio:.2}");
            }
        }
    }
}
