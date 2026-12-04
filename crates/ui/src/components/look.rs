//! Shared visual language: kit theme, tooltip look, and interaction shades.

use ranki_motion::animations;
use rune::{Color, El, HelpLook, TextStyle};
use rune_kit as kit;

use crate::app::State;
use crate::pointer;
use crate::theme::Space;
use crate::theme::{
    BORDER_WIDTH, Bordered, Palette, Rounding, Style, Theme, accent_hover,
    accent_press, alpha, blend, danger_hover, danger_press,
};

/// The Rune component theme for one appearance.
#[must_use]
pub fn kit(colors: Palette, theme: Theme) -> kit::Kit {
    let mut kit = kit::Kit::from_palette(kit::PaletteSeed {
        bg: colors.base,
        fg: colors.text,
        accent: colors.mauve,
    });
    kit.c.page = colors.base;
    kit.c.bg_base = colors.base;
    kit.c.bg_deep = colors.crust;
    kit.c.layer_01 = colors.mantle;
    kit.c.layer_02 = colors.surface0;
    kit.c.layer_03 = colors.surface1;
    kit.c.layer_04 = colors.surface1;
    kit.c.text_base = colors.text;
    kit.c.text_muted = colors.subtext;
    kit.c.text_faint = colors.overlay;
    kit.c.icon_base = colors.text;
    kit.c.icon_muted = colors.subtext;
    kit.c.icon_faint = colors.overlay;
    kit.c.border_muted = colors.surface0;
    kit.c.border_base = colors.surface0;
    kit.c.border_strong = colors.surface1;
    kit.c.border_focus = colors.mauve;
    kit.c.hover = blend(colors.surface0, colors.surface1, 0.5);
    kit.c.pressed = colors.surface1;
    kit.c.bg_accent = colors.mauve;
    kit.c.text_accent = colors.mauve;
    kit.c.icon_accent = colors.mauve;
    kit.c.scrim = alpha(colors.crust, 0.7);
    // A switch knob keeps the light end of the appearance in both flavors: the
    // sheen tops it with white, so a dark knob reads as a dent rather than a
    // raised pill.
    kit.c.knob = if theme == Theme::Dark {
        colors.text
    } else {
        colors.base
    };
    kit.c.knob_on = kit.c.knob;
    // Kit widgets (fields, menus, switches) round on the app's scale, so a
    // field looks the same whichever side of the kit drew it.
    kit.radius = kit::Radius {
        xs: Rounding::Mark.px(),
        sm: Rounding::Chip.px(),
        md: Rounding::Control.px(),
        lg: Rounding::Panel.px(),
        xl: Rounding::Sheet.px(),
    };
    // Every dialog in the app shares one shape, title and scrim.
    kit.metrics.dialog = Some(kit::DialogMetrics {
        radius: Rounding::Sheet.px(),
        padding: Space::SECTION.px(),
        title: Some(TextStyle::new(20.0, 700.0)),
    });
    // Switches keep the 52 by 32 track the app draws everywhere.
    kit.metrics.switch = Some(kit::BySize {
        mini: kit::SwitchMetrics {
            track_width: 52.0,
            track_height: 32.0,
            knob_width: 24.0,
            knob_height: 24.0,
            inset: 4.0,
        },
        ..kit::SwitchMetrics::NS_SWITCH
    });
    kit
}

/// How far a page or panel scroll bar keeps its thumb from the viewport's end
/// edge, and from its top and bottom.
pub const SCROLL_BAR_GAP: f32 = 8.0;

/// The bar a page or a panel scrolls behind: up whenever its content overflows,
/// rather than an overlay that fades out after the last scroll. Its thumb reads
/// 3:1 against the fill it scrolls over in either appearance, and keeps off the
/// viewport's edges.
#[must_use]
pub fn page_scroll_bar(kit: &kit::Kit, colors: Palette) -> kit::ScrollBarStyle {
    kit::ScrollBarStyle::from_kit(kit)
        .always_visible()
        .track_inset(SCROLL_BAR_GAP)
        .track_offset(0.0, SCROLL_BAR_GAP)
        .thumb(alpha(colors.mauve, 0.75))
        .thumb_hover(colors.mauve)
}

/// Seconds the pointer rests before the first tooltip appears.
pub const TOOLTIP_DELAY: f64 = 0.25;
/// Seconds after a tooltip closes during which moving to another shows it at once.
pub const TOOLTIP_SWITCH_DELAY: f64 = 0.5;

/// Shared tooltip look. The first hover waits, moving between help targets does
/// not, and tooltips appear and disappear without a fade.
#[must_use]
pub fn tooltip_look(colors: Palette, theme: Theme) -> HelpLook {
    HelpLook::system(theme == Theme::Dark)
        .fill(colors.mantle)
        .ink(colors.text)
        .ring(BORDER_WIDTH, colors.surface1)
        .radius(Rounding::Control.px())
        .padding(Space::GROUP.px(), Space::INLINE.px())
        .font(TextStyle::new(13.0, 500.0).lh(18.0))
        .max_width(Some(260.0))
        .gap(Space::RELATED.px())
        .margin(Space::INLINE.px())
        .row_gap(2.0)
        .delay(TOOLTIP_DELAY)
        .skip_delay(TOOLTIP_SWITCH_DELAY)
        .fade(0.0, 0.0, 1.0)
}

/// Visual weight of an action button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Neutral,
    Danger,
}

impl ButtonTone {
    /// Whether a keycap sits on the accent ink used by filled accent buttons.
    #[must_use]
    pub const fn uses_accent_ink(self) -> bool {
        !matches!(self, Self::Neutral)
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
pub fn tone_shades(tone: ButtonTone, style: Style) -> Shades {
    let colors = style.colors;
    match tone {
        ButtonTone::Primary => Shades {
            border: alpha(colors.text, 0.0),
            fill: colors.mauve,
            ink: style.ink(),
            hover: accent_hover(style.theme),
            press: accent_press(style.theme),
            focus: style.ink(),
        },
        ButtonTone::Neutral => neutral_shades(colors),
        ButtonTone::Danger => Shades {
            border: alpha(colors.text, 0.0),
            fill: colors.red,
            ink: style.ink(),
            hover: danger_hover(style.theme),
            press: danger_press(style.theme),
            focus: style.ink(),
        },
    }
}

fn neutral_shades(colors: Palette) -> Shades {
    // The hover stops short of surface1: Latte body text only clears 4.5:1
    // on a fill that stays between surface0 and surface1.
    Shades {
        border: colors.surface1,
        fill: colors.surface0,
        ink: colors.text,
        hover: blend(colors.surface0, colors.surface1, 0.5),
        press: blend(colors.surface0, colors.surface1, 0.75),
        focus: colors.mauve,
    }
}

/// Applies one interaction's rest, hover, pressed, and focus visuals. The
/// element records the button that presses it, so only the left one shows the
/// pressed fill.
#[must_use]
pub fn interaction(shades: Shades, element: El) -> El {
    let motion = animations();
    motion.press.press(
        motion.hover.hover(
            pointer::watch::<State>(element)
                .rim(shades.border)
                .focus_ring(2.0, 2.0, shades.focus)
                .hover_fill(shades.hover)
                .press_fill(pointer::press_fill(shades.hover, shades.press)),
        ),
    )
}

/// Applies one interaction and the pointer cursor used by pressable controls.
/// Controls that keep the default cursor call `interaction` directly.
#[must_use]
pub fn pressable(shades: Shades, element: El) -> El {
    interaction(shades, element).cursor(rune::Cursor::Pointer)
}

#[cfg(test)]
mod tests {
    use super::{ButtonTone, kit, tone_shades};
    use crate::theme::{Style, Theme, palette};

    /// A knob that takes the appearance's text color turns dark in the light
    /// theme and the switch reads as pressed in, not raised.
    #[test]
    fn a_switch_knob_stays_light_in_both_appearances() {
        for theme in [Theme::Dark, Theme::Light] {
            let kit = kit(palette(theme), theme);
            assert_eq!(kit.c.knob_on, kit.c.knob, "{theme:?}");
            let luminance = kit.c.knob.luminance();
            assert!(luminance > 0.5, "{theme:?} knob is {luminance} light");
        }
    }

    #[test]
    fn accent_ink_flag_matches_button_shades() {
        let tones =
            [ButtonTone::Primary, ButtonTone::Neutral, ButtonTone::Danger];
        for (theme, tone) in [Theme::Dark, Theme::Light]
            .into_iter()
            .flat_map(|theme| tones.map(|tone| (theme, tone)))
        {
            let style = Style::new(palette(theme), theme);
            assert_eq!(
                tone.uses_accent_ink(),
                tone_shades(tone, style).ink == style.ink(),
                "{tone:?} on {theme:?}"
            );
        }
    }
}
