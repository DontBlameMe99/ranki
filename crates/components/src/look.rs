//! Shared visual language: kit theme, tooltip look, and interaction shades.

use rune::{HelpLook, TextStyle};
use rune_kit as kit;

use crate::theme::Space;
use crate::theme::{BORDER_WIDTH, Palette, Rounding, Theme, alpha, blend};

/// How a switch track paints over its fill: one flat color in either theme,
/// since the kit's sheen would draw it two-tone.
#[must_use]
pub fn switch_look(kit: &kit::Kit) -> kit::SwitchLook {
    kit::SwitchLook {
        sheen: false,
        ..kit::SwitchLook::kit(kit)
    }
}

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
    // A switch knob keeps the light end of the palette: its white top would
    // read as a dent on a dark fill rather than a raised pill.
    kit.c.knob = if theme.is_dark() {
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
    kit.metrics.switch_look = Some(switch_look(&kit));
    kit
}

/// How far a page scroll bar keeps its thumb from the viewport's end edge, and
/// from its top and bottom.
pub const SCROLL_BAR_GAP: f32 = 8.0;

/// How wide a panel bar's strip is, then its thumb at rest and under the
/// pointer. `ScrollBarStyle` exposes no getter for the kit's own, so these
/// restate them: 14, 6, and 10 points.
const PANEL_SCROLL_BAR: (f32, f32, f32) = (14.0, 6.0, 10.0);

/// The bar an overflowing viewport scrolls behind: up rather than an overlay
/// that fades out after the last scroll, its thumb reading 3:1 against the fill
/// it scrolls over in either appearance.
fn scroll_bar(kit: &kit::Kit, colors: Palette) -> kit::ScrollBarStyle {
    kit::ScrollBarStyle::from_kit(kit)
        .always_visible()
        .thumb(alpha(colors.mauve, 0.75))
        .thumb_hover(colors.mauve)
}

/// The bar a page scrolls behind, clear of the window's end edge.
#[must_use]
pub fn page_scroll_bar(kit: &kit::Kit, colors: Palette) -> kit::ScrollBarStyle {
    scroll_bar(kit, colors)
        .track_inset(SCROLL_BAR_GAP)
        .track_offset(0.0, SCROLL_BAR_GAP)
}

/// The bar a rounded panel scrolls behind: flush against the panel's rim, which
/// keeps its one point to itself, and shaped at both ends by the panel's own
/// rounding.
pub(crate) fn panel_scroll_bar(
    kit: &kit::Kit,
    colors: Palette,
) -> kit::ScrollBarStyle {
    let (strip, thumb, hover) = PANEL_SCROLL_BAR;
    scroll_bar(kit, colors)
        // `webkit_parts` is the only builder that clears the thumb's gap from
        // the strip's edge, which is what holds it off the rim.
        .webkit_parts(strip, 0.0, 0.0)
        .width(thumb)
        .hover_width(hover)
        .track_offset(0.0, BORDER_WIDTH)
}

/// Seconds the pointer rests before the first tooltip appears.
pub const TOOLTIP_DELAY: f64 = 0.25;
/// Seconds after a tooltip closes during which moving to another shows it at once.
pub const TOOLTIP_SWITCH_DELAY: f64 = 0.5;

/// Shared tooltip look. The first hover waits, moving between help targets does
/// not, and tooltips appear and disappear without a fade.
#[must_use]
pub fn tooltip_look(colors: Palette, theme: Theme) -> HelpLook {
    HelpLook::system(theme.is_dark())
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

#[cfg(test)]
mod tests {
    use super::{kit, switch_look};
    use crate::theme::{Theme, palette};

    /// A knob that takes the appearance's text color turns dark in the light
    /// theme and the switch reads as pressed in, not raised.
    #[test]
    fn a_switch_knob_stays_light_in_every_appearance() {
        for theme in [Theme::Amoled, Theme::Dark, Theme::Light] {
            let kit = kit(palette(theme), theme);
            assert_eq!(kit.c.knob_on, kit.c.knob, "{theme:?}");
            let luminance = kit.c.knob.luminance();
            assert!(luminance > 0.5, "{theme:?} knob is {luminance} light");
        }
    }

    /// A switch track is one flat fill, so the kit's sheen never draws it
    /// two-tone.
    #[test]
    fn a_switch_track_paints_one_flat_fill() {
        for theme in [Theme::Amoled, Theme::Dark, Theme::Light] {
            let kit = kit(palette(theme), theme);
            let look = switch_look(&kit);
            assert!(!look.sheen, "{theme:?} track sheens");
            assert_eq!(kit.metrics.switch_look, Some(look), "{theme:?}");
        }
    }
}
