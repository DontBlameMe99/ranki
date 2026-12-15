use rune::tok::Family;
use rune::{Anim, HelpLook, Spring, TextStyle};
use rune_kit as kit;

use crate::theme::Space;
use crate::theme::{BORDER_WIDTH, Palette, Rounding, Theme, alpha, blend};

#[must_use]
pub fn switch_look(kit: &kit::Kit) -> kit::SwitchLook {
    kit::SwitchLook {
        sheen: false,
        ..kit::SwitchLook::kit(kit)
    }
}

#[must_use]
pub fn kit(colors: Palette, theme: Theme, animations: bool) -> kit::Kit {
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
    kit.c.knob = if theme.is_dark() {
        colors.text
    } else {
        colors.base
    };
    kit.c.knob_on = kit.c.knob;
    kit.radius = kit::Radius {
        xs: Rounding::Mark.px(),
        sm: Rounding::Chip.px(),
        md: Rounding::Control.px(),
        lg: Rounding::Panel.px(),
        xl: Rounding::Sheet.px(),
    };
    kit.metrics.dialog = Some(kit::DialogMetrics {
        radius: Rounding::Sheet.px(),
        padding: Space::SECTION.px(),
        title: Some(TextStyle::new(20.0, 700.0)),
    });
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
    kit.metrics.text_area = Some(kit::TextAreaMetrics {
        style: TextStyle::new(16.0, 400.0)
            .lh(27.2)
            .family(Family::Named("Inter, Liberation Sans")),
        padding: Space::BLOCK.px(),
    });
    kit.metrics.text_area_min_height = Some(0.0);
    if !animations {
        kit.motion.control = Spring::NONE;
        kit.motion.overlay = Spring::NONE;
        kit.motion.disclosure = Spring::NONE;
        kit.motion.hover = Some((Anim::INSTANT, Anim::INSTANT));
        kit.motion.press = Some((Anim::INSTANT, Anim::INSTANT));
    }
    kit
}

pub(crate) const SCROLL_BAR_GAP: f32 = 8.0;

const PANEL_SCROLL_BAR: (f32, f32, f32) = (14.0, 6.0, 10.0);

fn scroll_bar(kit: &kit::Kit, colors: Palette) -> kit::ScrollBarStyle {
    kit::ScrollBarStyle::from_kit(kit)
        .always_visible()
        .thumb(alpha(colors.mauve, 0.75))
        .thumb_hover(colors.mauve)
}

#[must_use]
pub(crate) fn page_scroll_bar(
    kit: &kit::Kit,
    colors: Palette,
) -> kit::ScrollBarStyle {
    scroll_bar(kit, colors)
        .track_inset(SCROLL_BAR_GAP)
        .track_offset(0.0, SCROLL_BAR_GAP)
}

pub(crate) fn panel_scroll_bar(
    kit: &kit::Kit,
    colors: Palette,
) -> kit::ScrollBarStyle {
    let (strip, thumb, hover) = PANEL_SCROLL_BAR;
    scroll_bar(kit, colors)
        .webkit_parts(strip, 0.0, 0.0)
        .width(thumb)
        .hover_width(hover)
        .track_offset(0.0, BORDER_WIDTH)
}

pub(crate) const TOOLTIP_DELAY: f64 = 0.25;
pub(crate) const TOOLTIP_SWITCH_DELAY: f64 = 0.5;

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
