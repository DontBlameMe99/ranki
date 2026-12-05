//! How much an action button asks of the reader: its tones and their shades.
//!
//! A tone says what a control does, not where it sits. Every screen picks from
//! the same five, so the loudest action on a page is the one the page leads
//! with, and a quiet action never borrows the accent.

use ranki_motion::animations;
use rune::{Color, El};

use crate::pointer;
use crate::theme::{
    Bordered, Palette, Style, accent_hover, accent_press, blend,
    control_border, danger_hover, danger_press,
};

/// Visual weight of an action button.
///
/// * [`Tone::Primary`]: the one action a panel leads with, on the accent fill.
/// * [`Tone::Neutral`]: a filled secondary action, on a raised surface.
/// * [`Tone::Destructive`]: an action that deletes, on the danger fill.
/// * [`Tone::Ghost`]: a quiet action with no container until the pointer
///   reaches it, for headers, toolbars, and rows.
/// * [`Tone::Outline`]: a secondary action that keeps a rim and no fill, for
///   dialogs and anything beside a filled button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Neutral,
    Destructive,
    Ghost,
    Outline,
}

impl Tone {
    /// Every tone, in the order from loudest to quietest.
    pub const ALL: [Self; 5] = [
        Self::Primary,
        Self::Neutral,
        Self::Destructive,
        Self::Ghost,
        Self::Outline,
    ];

    /// Whether the ink on this tone is the accent ink, which the keycap
    /// tint and the hover shades follow.
    #[must_use]
    pub const fn uses_accent_ink(self) -> bool {
        matches!(self, Self::Primary | Self::Destructive)
    }

    /// Whether the tone draws a filled box at rest.
    #[must_use]
    pub const fn filled(self) -> bool {
        !matches!(self, Self::Ghost | Self::Outline)
    }
}

/// Outline, rest fill, ink, hover fill, pressed fill, and focus ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shades {
    pub border: Color,
    pub fill: Color,
    pub ink: Color,
    pub hover: Color,
    pub press: Color,
    pub focus: Color,
}

/// The shades a tone paints with.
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
    // The hover stops short of surface1: Latte body text only clears 4.5:1
    // on a fill that stays between surface0 and surface1.
    Shades {
        border: control_border(colors),
        fill: colors.surface0,
        ink: colors.text,
        hover: blend(colors.surface0, colors.surface1, 0.5),
        press: blend(colors.surface0, colors.surface1, 0.75),
        focus: colors.mauve,
    }
}

/// Applies one interaction's rest, hover, pressed, and focus visuals. The
/// element records the button that presses it, so only the left one shows the
/// pressed fill. A finger has no hover, so it shows the pressed fill alone.
#[must_use]
pub fn interaction<S: 'static>(shades: Shades, element: El) -> El {
    // Every tone draws its rim, even the transparent one: the border is part
    // of the box, so a label sits the same distance from the edge whichever
    // tone it carries.
    let mut sized = pointer::watch::<S>(element)
        .rim(shades.border)
        .focus_ring(2.0, 2.0, shades.focus)
        .press_fill(pointer::press_fill(shades.hover, shades.press));
    if pointer::hovers() {
        sized = sized.hover_fill(shades.hover);
    }
    let motion = animations();
    motion.press.press(motion.hover.hover(sized))
}

/// Applies one interaction and the pointer cursor used by pressable controls.
/// Controls that keep the default cursor call [`interaction`] directly.
#[must_use]
pub fn pressable<S: 'static>(shades: Shades, element: El) -> El {
    interaction::<S>(shades, element).cursor(rune::Cursor::Pointer)
}

#[cfg(test)]
mod tests {
    use super::{Tone, shades};
    use crate::theme::{Style, Theme, contrast, palette};
    use rune::Color;

    fn styles() -> impl Iterator<Item = (Theme, Style)> {
        [Theme::Amoled, Theme::Dark, Theme::Light]
            .into_iter()
            .map(|theme| (theme, Style::new(palette(theme), theme)))
    }

    #[test]
    fn a_ghost_keeps_no_box_until_the_pointer_reaches_it() {
        for (theme, style) in styles() {
            let shades = shades(Tone::Ghost, style);
            assert_eq!(shades.fill, Color::TRANSPARENT);
            assert_eq!(shades.border, Color::TRANSPARENT);
            assert_ne!(shades.hover, shades.fill, "{theme:?} hover");
            assert_ne!(shades.press, shades.hover, "{theme:?} press");
        }
    }

    #[test]
    fn an_outline_keeps_its_rim_and_no_fill() {
        for (theme, style) in styles() {
            let shades = shades(Tone::Outline, style);
            assert_eq!(shades.fill.a, 0.0, "{theme:?} fill");
            assert!(shades.border.a > 0.0, "{theme:?} rim");
            assert!(
                contrast(shades.border, style.colors.base) >= 3.0,
                "{theme:?} rim clears 3:1 on the page"
            );
        }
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
                let ratio = contrast(shades.ink, shades.fill);
                assert!(ratio >= 4.5, "{tone:?} on {theme:?} reads {ratio:.2}");
            }
        }
    }

    #[test]
    #[expect(
        clippy::excessive_nesting,
        reason = "a test walks the tones inside the appearances"
    )]
    fn accent_ink_is_claimed_by_the_tones_that_fill_with_it() {
        for (_, style) in styles() {
            for tone in Tone::ALL {
                assert_eq!(
                    tone.uses_accent_ink(),
                    shades(tone, style).ink == style.ink(),
                    "{tone:?}"
                );
            }
        }
    }

    #[test]
    fn only_ghost_and_outline_rest_without_a_box() {
        assert_eq!(
            Tone::ALL.map(Tone::filled),
            [true, true, true, false, false]
        );
    }
}
