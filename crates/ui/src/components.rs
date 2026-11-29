//! Shared widgets: buttons, keycaps, panels, icons, and the kit theme.

use rune::{Color, El, HelpLook, Icon, TextStyle, col, el, row, text};
use rune_kit as kit;

use crate::theme::{
    BUTTON_HEIGHT, BUTTON_PADDING_X, BUTTON_RADIUS, BUTTON_TEXT_SIZE, Palette,
    SPACE_BLOCK, SPACE_GROUP, SPACE_INLINE, SPACE_RELATED, SPACE_SECTION,
    Style, Theme, accent_hover, accent_press, alpha, blend, danger_hover,
    danger_press, keycap_ink,
};

/// The Rune component theme for one appearance.
#[must_use]
pub fn kit(colors: Palette, _theme: Theme) -> kit::Kit {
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
    // Every dialog in the app shares one shape, title and scrim.
    kit.metrics.dialog = Some(kit::DialogMetrics {
        radius: 24.0,
        padding: SPACE_SECTION,
        title: Some(TextStyle::new(20.0, 700.0)),
    });
    kit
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
        .ring(1.0, colors.surface1)
        .radius(10.0)
        .padding(SPACE_GROUP, SPACE_INLINE)
        .font(TextStyle::new(13.0, 500.0).lh(18.0))
        .max_width(Some(260.0))
        .gap(SPACE_RELATED)
        .margin(SPACE_INLINE)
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

/// Applies one interaction's rest, hover, pressed, and focus visuals.
#[must_use]
pub fn interaction(shades: Shades, element: El) -> El {
    element
        .border(1.0, shades.border)
        .focus_ring(2.0, 2.0, shades.focus)
        .hover_fill(shades.hover)
        .press_fill(shades.press)
}

/// A filled action button `label` wide. Attach its handler with `.on_press`.
#[must_use]
pub fn button(style: Style, tone: ButtonTone, label: impl Into<String>) -> El {
    let shades = tone_shades(tone, style);
    interaction(
        shades,
        row()
            .items_center()
            .justify_center()
            .gap(SPACE_GROUP)
            .h(BUTTON_HEIGHT)
            .px(BUTTON_PADDING_X)
            .radius(BUTTON_RADIUS)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(BUTTON_TEXT_SIZE, 600.0))
            .cursor(rune::Cursor::Pointer)
            .child(text(label).color(shades.ink)),
    )
}

/// Standard panel surface used by screens, sync, and dialogs.
#[must_use]
pub fn panel(colors: Palette) -> El {
    col()
        .gap(SPACE_BLOCK)
        .padding(SPACE_SECTION)
        .radius(24.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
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
    row()
        .px(SPACE_GROUP)
        .py(SPACE_INLINE)
        .radius(6.0)
        .fill(fill)
        .color(ink)
        .font(TextStyle::new(11.0, 600.0))
        .child(text(label).color(ink))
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

/// The search bar shell: 44 pt, rounded, flat `surface0` fill. Add the
/// leading icon, the `text_input` and an optional trailing keycap.
#[must_use]
pub fn search_shell(colors: Palette, width: f32) -> El {
    row()
        .h(BUTTON_HEIGHT)
        .w(width)
        .max_w(460.0)
        .px(SPACE_RELATED)
        .gap(SPACE_GROUP)
        .items_center()
        .radius(12.0)
        .fill(colors.surface0)
}

/// A one point divider that fills its row.
#[must_use]
pub fn divider(color: Color) -> El {
    el().w_full().h(1.0).fill(color)
}
