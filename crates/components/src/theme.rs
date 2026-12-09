//! Catppuccin palette and layout tokens for the Rune UI.
//!
//! The shared vocabulary lands before every screen adopts it.

mod border;
mod space;
mod swatches;

use ranki_model::ThemeChoice;
use rune::Color;
use rune::color::{hex, srgb_decode, srgb_encode};
use rune::tok::TextStyle;
use std::sync::OnceLock;

pub use border::{
    BORDER_WIDTH, Bordered, Edge, OVERLAY_BORDER_WIDTH, Rounding,
};
pub use space::{Pad, Space};
pub use swatches::card_colors;

/// The appearance a view draws in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    /// Dark Mocha on a true black backdrop, for OLED screens.
    Amoled,
    Dark,
    Light,
}

impl Theme {
    /// Whether the appearance paints light ink on dark surfaces.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        !matches!(self, Self::Light)
    }
}

/// Resolves the configured choice against the current window appearance.
///
/// `amoled` only changes a dark appearance, because the light one has no page
/// to darken.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two flags answer different questions: the desktop's look, and the user's OLED choice"
)]
#[must_use]
pub const fn resolve_theme(
    system_dark: bool,
    choice: ThemeChoice,
    amoled: bool,
) -> Theme {
    let dark = match choice {
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
        ThemeChoice::System => system_dark,
    };
    match (dark, amoled) {
        (true, true) => Theme::Amoled,
        (true, false) => Theme::Dark,
        (false, _) => Theme::Light,
    }
}

/// A flat Catppuccin role set. Every view reads colors from here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub base: Color,
    pub mantle: Color,
    pub crust: Color,
    pub surface0: Color,
    pub surface1: Color,
    pub text: Color,
    pub subtext: Color,
    pub overlay: Color,
    pub mauve: Color,
    pub red: Color,
    pub peach: Color,
    pub green: Color,
    pub blue: Color,
    pub teal: Color,
}

fn h(value: &str) -> Color {
    hex(value).unwrap_or(Color::TRANSPARENT)
}

/// Dark Catppuccin Mocha. Views ask for a palette many times per frame, so the
/// fourteen colours are parsed once.
#[must_use]
pub fn mocha() -> Palette {
    static PARSED: OnceLock<Palette> = OnceLock::new();
    *PARSED.get_or_init(|| Palette {
        base: h("#1e1e2e"),
        mantle: h("#181825"),
        crust: h("#11111b"),
        surface0: h("#313244"),
        surface1: h("#45475a"),
        text: h("#cdd6f4"),
        subtext: h("#a6adc8"),
        overlay: h("#7f849c"),
        mauve: h("#cba6f7"),
        red: h("#f38ba8"),
        peach: h("#fab387"),
        green: h("#a6e3a1"),
        blue: h("#89b4fa"),
        teal: h("#94e2d5"),
    })
}

/// Light Catppuccin Latte, parsed once like [`mocha`].
#[must_use]
pub fn latte() -> Palette {
    static PARSED: OnceLock<Palette> = OnceLock::new();
    *PARSED.get_or_init(|| Palette {
        base: h("#eff1f5"),
        mantle: h("#e6e9ef"),
        crust: h("#dce0e8"),
        surface0: h("#ccd0da"),
        surface1: h("#bcc0cc"),
        text: h("#4c4f69"),
        subtext: h("#6c6f85"),
        overlay: h("#8c8fa1"),
        mauve: h("#8839ef"),
        red: h("#d20f39"),
        peach: h("#fe640b"),
        green: h("#40a02b"),
        blue: h("#1e66f5"),
        teal: h("#179299"),
    })
}

/// Dark Mocha on a true black backdrop, for OLED screens.
///
/// The page, the panels, and the deep layer all drop to black, because the
/// window fills with one role and a screen's page with another: leaving either
/// lit would keep most of the window's pixels on. Surface roles keep Mocha's,
/// so the stage, the controls, and every rim hold their contrast.
#[must_use]
pub fn amoled() -> Palette {
    static PARSED: OnceLock<Palette> = OnceLock::new();
    *PARSED.get_or_init(|| Palette {
        base: h("#000000"),
        mantle: h("#000000"),
        crust: h("#000000"),
        ..mocha()
    })
}

#[must_use]
pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Amoled => amoled(),
        Theme::Dark => mocha(),
        Theme::Light => latte(),
    }
}

/// Parses `#rgb`, `rgb`, `#rrggbb`, and `rrggbb` into an opaque linear color.
#[must_use]
pub fn parse_hex_color(input: &str) -> Option<Color> {
    let trimmed = input.trim();
    let raw = trimmed.strip_prefix('#').unwrap_or(trimmed);
    let value = match raw.len() {
        3 => {
            let r = raw.get(0..1)?;
            let g = raw.get(1..2)?;
            let b = raw.get(2..3)?;
            format!("#{r}{r}{g}{g}{b}{b}")
        }
        6 => format!("#{raw}"),
        _ => return None,
    };
    hex(&value)
}

/// Applies alpha to a role color without introducing a new hue.
#[must_use]
pub fn alpha(color: Color, amount: f32) -> Color {
    color.alpha(amount)
}

#[must_use]
pub fn accent_ink(theme: Theme) -> Color {
    match theme {
        Theme::Amoled | Theme::Dark => mocha().crust,
        Theme::Light => h("#ffffff"),
    }
}

/// Mixes two roles in sRGB light, matching the original token arithmetic.
#[must_use]
pub fn blend(from: Color, to: Color, amount: f32) -> Color {
    let t = amount.clamp(0.0, 1.0);
    let mix = |start: f32, end: f32| start + (end - start) * t;
    let encoded = |value: f32| srgb_encode(value.clamp(0.0, 1.0));
    let channel =
        |start: f32, end: f32| srgb_decode(mix(encoded(start), encoded(end)));
    Color {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: mix(from.a, to.a),
    }
}

/// Hover shade for an accent fill: mauve lifted toward white in Mocha and
/// pulled toward the text in Latte, so the label keeps its contrast either way.
#[must_use]
pub fn accent_hover(theme: Theme) -> Color {
    let colors = palette(theme);
    match theme {
        Theme::Amoled | Theme::Dark => blend(colors.mauve, h("#ffffff"), 0.12),
        Theme::Light => blend(colors.mauve, colors.text, 0.12),
    }
}

/// Pressed shade for an accent fill: mauve pulled toward crust.
#[must_use]
pub fn accent_press(theme: Theme) -> Color {
    let colors = palette(theme);
    blend(colors.mauve, colors.crust, 0.14)
}

/// Hover shade for a red fill: red lifted toward white.
#[must_use]
pub fn danger_hover(theme: Theme) -> Color {
    blend(palette(theme).red, h("#ffffff"), 0.12)
}

/// Pressed shade for a red fill: red pulled toward crust.
#[must_use]
pub fn danger_press(theme: Theme) -> Color {
    let colors = palette(theme);
    blend(colors.red, colors.crust, 0.14)
}

/// Keycap ink on a `surface1` notch. Mockup `subtext` reaches 4.2:1 at 11px,
/// below WCAG AA. `text` clears it in Mocha, and Latte needs a 15% darker
/// shade of the same role to clear 4.5:1 on the light notch.
#[must_use]
pub fn keycap_ink(colors: Palette) -> Color {
    if srgb_encode(colors.base.r) > 0.5 {
        blend(
            colors.text,
            Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            0.15,
        )
    } else {
        colors.text
    }
}

/// Palette plus resolved theme, passed by value to shared element helpers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub colors: Palette,
    pub theme: Theme,
}

impl Style {
    #[must_use]
    pub const fn new(colors: Palette, theme: Theme) -> Self {
        Self { colors, theme }
    }

    /// Ink used on mauve fills.
    #[must_use]
    pub fn ink(self) -> Color {
        accent_ink(self.theme)
    }
}

/// Field placeholder ink. Latte `subtext` reaches only 3.2:1 on a `surface0`
/// input, so light placeholders use a darker ink that clears 4.5:1 on both
/// input roles.
#[must_use]
pub fn placeholder_color(theme: Theme) -> Color {
    match theme {
        Theme::Amoled | Theme::Dark => mocha().subtext,
        Theme::Light => {
            // A screen asks for this many times per pass, so the literal is
            // parsed once instead of on every call.
            static LIGHT: OnceLock<Color> = OnceLock::new();
            *LIGHT.get_or_init(|| h("#545869"))
        }
    }
}

/// Rim of a bounded control: a text field, the number stepper, or a segmented
/// track. WCAG 1.4.11 asks for 3:1 against the surface the control sits on,
/// and both Catppuccin flavors stop below 2.5:1 at `surface2`, so the rim uses
/// the first overlay that clears it.
#[must_use]
pub fn control_border(colors: Palette) -> Color {
    static DARK_RIM: OnceLock<Color> = OnceLock::new();
    static LIGHT_RIM: OnceLock<Color> = OnceLock::new();
    if srgb_encode(colors.base.r) > 0.5 {
        *LIGHT_RIM.get_or_init(|| h("#7c7f93"))
    } else {
        *DARK_RIM.get_or_init(|| h("#6c7086"))
    }
}

/// Body ink for captions, descriptions, and unselected control labels. Latte
/// `subtext` reaches only 4.37:1 on base, below AA, so light text steps down to
/// `subtext1` at 5.5:1. Mocha `subtext` already clears 7.3:1.
#[must_use]
pub fn muted_ink(colors: Palette) -> Color {
    static LIGHT_INK: OnceLock<Color> = OnceLock::new();
    if srgb_encode(colors.base.r) > 0.5 {
        *LIGHT_INK.get_or_init(|| h("#5c5f77"))
    } else {
        colors.subtext
    }
}

/// Rating hue: Again red, Hard peach, Good green, Easy blue.
#[must_use]
pub fn rating_fill(code: u8, theme: Theme) -> Color {
    let colors = palette(theme);
    match code {
        1 => colors.red,
        2 => colors.peach,
        3 => colors.green,
        4 => colors.blue,
        _ => colors.mauve,
    }
}

/// Solid label color. Latte keeps labels readable instead of tinting them.
#[must_use]
pub fn rating_label(code: u8, theme: Theme) -> Color {
    match theme {
        Theme::Amoled | Theme::Dark => rating_fill(code, theme),
        Theme::Light => latte().text,
    }
}

#[must_use]
pub fn queue_color(code: u8, theme: Theme) -> Color {
    let colors = palette(theme);
    match code {
        0 => colors.blue,
        1 => colors.red,
        2 => colors.green,
        _ => colors.mauve,
    }
}

/// Text-safe queue color. Latte green fails 4.5:1 on raised surfaces.
#[must_use]
pub fn queue_text(code: u8, theme: Theme) -> Color {
    match (theme, code) {
        (Theme::Light, 2) => latte().text,
        _ => queue_color(code, theme),
    }
}

/// How many accents a deck can take.
const DECK_HUES: u32 = 6;

/// The hue a deck carries on every screen. The first letter of the deck's own
/// name picks it, so the deck table, the browser, and the add-card deck picker
/// agree, and a reader can guess a deck's color from its name. Another
/// character takes its hue from its own code point, so an accented name keeps
/// one hue in either case.
#[must_use]
pub fn deck_hue(path: &str, colors: Palette) -> Color {
    let name = path.rsplit("::").next().unwrap_or(path);
    let letter = name.chars().next().map_or(0, |first| {
        let lowered = first.to_lowercase().next().unwrap_or(first);
        if lowered.is_ascii_lowercase() {
            u32::from(lowered).saturating_sub(u32::from(b'a'))
        } else {
            u32::from(lowered)
        }
    });
    match letter % DECK_HUES {
        0 => colors.mauve,
        1 => colors.blue,
        2 => colors.teal,
        3 => colors.green,
        4 => colors.peach,
        _ => colors.red,
    }
}

/// The hue a tag carries on every screen. A tag takes the hue from its own
/// name by the rule decks follow, so the tag list, the browser's tags, and the
/// tag field all agree, and a reader can guess a tag's color from its name.
#[must_use]
pub fn tag_hue(name: &str, colors: Palette) -> Color {
    deck_hue(name, colors)
}

/// Ink for a hue on its tinted tag chip. Mocha accents draw on the tint as
/// they are. Every Latte accent falls short of 4.5:1 there, peach, green, and
/// teal worst, so light themes pull the hue toward the body text.
#[must_use]
pub fn tag_ink(hue: Color, colors: Palette) -> Color {
    if srgb_encode(colors.base.r) > 0.5 {
        blend(hue, colors.text, 0.7)
    } else {
        hue
    }
}

pub const FONT_FAMILY: &str = "Inter";
pub const MONO_FAMILY: &str = "JetBrains Mono";

/// Shared text roles. The line heights follow the Inter metrics used by the
/// mockups, so screens can drop their private per-size maps.
pub const TEXT_HEADING: TextStyle =
    TextStyle::new(28.0, 700.0).lh(34.0).tracking(-0.28);
pub const TEXT_SECTION: TextStyle = TextStyle::new(18.0, 700.0).lh(21.0);
pub const TEXT_LABEL: TextStyle = TextStyle::new(15.0, 600.0).lh(19.0);
pub const TEXT_CAPTION: TextStyle = TextStyle::new(13.0, 400.0).lh(16.0);
pub const TEXT_OVERLINE: TextStyle = TextStyle::new(11.0, 700.0).tracking(1.0);

/// Applies the shared line-height scale to a size and weight pair.
#[must_use]
pub fn text_style(size: f32, weight: f32) -> TextStyle {
    let line = match size {
        11.0 => 14.0,
        12.0 => 15.0,
        13.0 => 16.0,
        14.0 => 17.0,
        15.0 => 19.0,
        16.0 => 20.0,
        18.0 => 21.0,
        24.0 => 29.0,
        28.0 => 34.0,
        56.0 => 56.0,
        72.0 => 72.0,
        _ => size * 1.25,
    };
    TextStyle::new(size, weight).lh(line)
}

/// Shared geometry for action buttons. Height and padding stay on the
/// four-pixel grid; only color and label distinguish primary from secondary.
pub const BUTTON_HEIGHT: f32 = 44.0;
pub const BUTTON_PADDING_X: Space = Space::BLOCK;
pub const BUTTON_TEXT_SIZE: f32 = 14.0;

/// Padding inside a panel. Its corners come from [`Rounding`].
pub const PANEL_PADDING: Space = Space::SECTION;

/// Compact actions sit below the standard button.
pub const COMPACT_BUTTON_HEIGHT: f32 = 36.0;

/// Sidebar width. Dragging the rail's divider picks any width between the
/// icon-only minimum and the maximum, which is about a fifth wider.
pub const NAV_WIDTH: f32 = 232.0;
pub const NAV_WIDTH_MIN: f32 = 72.0;
pub const NAV_WIDTH_MAX: f32 = 280.0;
/// Windows narrower than this always show the icon-only rail.
pub const NAV_AUTO_COMPACT_WIDTH: f32 = 840.0;
/// Below this width the rail becomes a bottom bar with no side gutter.
pub const MOBILE_WIDTH: f32 = 640.0;
/// Height of the bottom navigation bar, including the space it keeps clear of
/// the phone's system gesture area.
pub const MOBILE_NAV_HEIGHT: f32 = 64.0;
/// Bottom padding inside the bottom bar, keeping its tabs off the phone's
/// system gesture area.
pub const MOBILE_NAV_INSET: Space = Space::GROUP;
/// Smallest tappable side of a mobile navigation item.
pub const MOBILE_TOUCH_TARGET: f32 = 44.0;
/// Grab strip on the rail's right edge.
pub const NAV_DIVIDER_WIDTH: f32 = 4.0;
pub const TOPBAR_HEIGHT: f32 = 72.0;
pub const FOOTER_HEIGHT: f32 = 64.0;
pub const STAGE_WIDTH: f32 = 1064.0;
pub const STAGE_HEIGHT: f32 = 528.0;
pub const STAGE_PADDING: Space = Space::GUTTER;
pub const CONTROL_HEIGHT: f32 = 76.0;
pub const RATING_GAP: Space = Space::RELATED;
pub const PROGRESS_WIDTH: f32 = 420.0;
pub const PROGRESS_HEIGHT: f32 = 6.0;
pub const PAGE_X: Space = Space::GUTTER;
/// Page content switches to its compact layout at or below this width.
/// Navigation and review use their own breakpoints.
pub const CONTENT_COMPACT_WIDTH: f32 = 960.0;
/// Fixed width of one queue-count column in the deck table.
pub const COUNT_COLUMN_WIDTH: f32 = 72.0;
/// Reserved width of the deck table action column, so rows never shift.
pub const ACTION_COLUMN_WIDTH: f32 = 120.0;

/// Clamps a dragged sidebar width to the rail's allowed range.
#[must_use]
pub const fn nav_width(width: f32) -> f32 {
    width.clamp(NAV_WIDTH_MIN, NAV_WIDTH_MAX)
}

/// Horizontal, top, and bottom page padding for one layout density.
///
/// The compact side gutter holds the page's scroll bar, which rides in it, so
/// an action against the trailing edge keeps clear of the thumb.
#[must_use]
pub const fn page_padding(compact: bool) -> (Space, Space, Space) {
    if compact {
        (Space::SECTION, Space::SECTION, Space::units(12))
    } else {
        (PAGE_X, Space::units(10), Space::units(16))
    }
}

/// True when page content uses the compact layout at this width.
#[must_use]
pub const fn compact_content(width: f32) -> bool {
    width <= CONTENT_COMPACT_WIDTH
}

/// True when a window is narrow enough to use the bottom navigation bar.
#[must_use]
pub const fn is_mobile_width(viewport_width: f32) -> bool {
    viewport_width < MOBILE_WIDTH
}

/// Width the side rail gets in this window. Phone widths use a bottom bar
/// instead, so the page keeps its full width; the saved width stays intact.
#[must_use]
pub fn visible_nav_width(viewport_width: f32, nav_width: f32) -> f32 {
    if is_mobile_width(viewport_width) {
        0.0
    } else if viewport_width < NAV_AUTO_COMPACT_WIDTH {
        NAV_WIDTH_MIN
    } else {
        nav_width
    }
}

/// Width left for a page after the rail and its page padding.
#[must_use]
pub fn page_width(viewport_width: f32, nav_width: f32) -> f32 {
    (viewport_width
        - visible_nav_width(viewport_width, nav_width)
        - PAGE_X.times(2).px())
    .max(0.0)
}

/// Fits the card into the window while keeping the desktop width as a cap.
#[must_use]
pub fn stage_width(viewport_width: f32) -> f32 {
    (viewport_width - PAGE_X.times(2).px()).clamp(0.0, STAGE_WIDTH)
}

/// The label a preview rating shows: a delay, or `(end)` when the card goes
/// home instead of coming back.
#[must_use]
pub fn preview_label(interval: i32) -> String {
    if interval == 0 {
        String::from("(end)")
    } else {
        interval_label(interval)
    }
}

/// Converts an interval in days or negative seconds into an Anki-style label.
#[must_use]
#[expect(
    clippy::integer_division,
    reason = "Anki labels bucket whole minutes, months, and years"
)]
pub fn interval_label(interval: i32) -> String {
    if interval < 0 {
        let seconds = interval.unsigned_abs();
        if seconds < 60 {
            format!("{seconds}s")
        } else {
            format!("{}m", seconds / 60)
        }
    } else if interval < 30 {
        format!("{interval}d")
    } else if interval < 365 {
        format!("{}mo", interval / 30)
    } else {
        format!("{}y", interval / 365)
    }
}

/// WCAG 2.1 relative luminance ratio for two opaque roles. Rune colors are
/// linear light already, so their luminance is the WCAG relative luminance.
#[must_use]
pub fn contrast(a: Color, b: Color) -> f32 {
    let (high, low) = {
        let (left, right) = (a.luminance(), b.luminance());
        if left >= right {
            (left, right)
        } else {
            (right, left)
        }
    };
    (high + 0.05) / (low + 0.05)
}

#[cfg(test)]
mod tests {
    use super::Space;
    use super::{
        BUTTON_HEIGHT, BUTTON_PADDING_X, BUTTON_TEXT_SIZE,
        COMPACT_BUTTON_HEIGHT, CONTENT_COMPACT_WIDTH, MOBILE_NAV_HEIGHT,
        MOBILE_NAV_INSET, MOBILE_TOUCH_TARGET, MOBILE_WIDTH,
        NAV_AUTO_COMPACT_WIDTH, NAV_WIDTH, NAV_WIDTH_MAX, NAV_WIDTH_MIN,
        PAGE_X, PANEL_PADDING, PROGRESS_HEIGHT, PROGRESS_WIDTH, Palette,
        RATING_GAP, STAGE_HEIGHT, STAGE_PADDING, STAGE_WIDTH, TEXT_CAPTION,
        TEXT_HEADING, TEXT_LABEL, TEXT_OVERLINE, TEXT_SECTION, Theme,
        accent_hover, accent_press, alpha, amoled, blend, compact_content,
        contrast, control_border, deck_hue, h, interval_label, is_mobile_width,
        keycap_ink, latte, mocha, muted_ink, nav_width, page_padding,
        page_width, palette, parse_hex_color, placeholder_color, rating_fill,
        rating_label, resolve_theme, stage_width, tag_hue, tag_ink, text_style,
        visible_nav_width,
    };
    use ranki_model::ThemeChoice;

    #[test]
    fn mocha_matches_the_mockup_exactly() {
        assert_eq!(mocha().base, h("#1e1e2e"));
        assert_eq!(mocha().surface0, h("#313244"));
        assert_eq!(mocha().mauve, h("#cba6f7"));
        assert_eq!(palette(Theme::Dark), mocha());
    }

    #[test]
    fn latte_is_the_light_mapping() {
        assert_eq!(latte().base, h("#eff1f5"));
        assert_eq!(latte().mauve, h("#8839ef"));
        assert_eq!(palette(Theme::Light), latte());
    }

    #[test]
    fn amoled_is_mocha_on_a_black_backdrop() {
        let colors = amoled();
        for role in [colors.base, colors.mantle, colors.crust] {
            assert_eq!(role, h("#000000"));
        }
        assert_eq!(palette(Theme::Amoled), colors);
        assert_eq!(
            Palette {
                base: mocha().base,
                mantle: mocha().mantle,
                crust: mocha().crust,
                ..colors
            },
            mocha()
        );
    }

    #[test]
    fn explicit_theme_beats_system_appearance() {
        assert_eq!(resolve_theme(false, ThemeChoice::Dark, false), Theme::Dark);
        assert_eq!(
            resolve_theme(true, ThemeChoice::Light, false),
            Theme::Light
        );
        assert_eq!(
            resolve_theme(true, ThemeChoice::System, false),
            Theme::Dark
        );
        assert_eq!(
            resolve_theme(false, ThemeChoice::System, false),
            Theme::Light
        );
    }

    #[test]
    fn amoled_darkens_only_a_dark_appearance() {
        assert_eq!(resolve_theme(true, ThemeChoice::Dark, true), Theme::Amoled);
        assert_eq!(
            resolve_theme(true, ThemeChoice::System, true),
            Theme::Amoled
        );
        assert_eq!(
            resolve_theme(false, ThemeChoice::System, true),
            Theme::Light
        );
        assert_eq!(resolve_theme(true, ThemeChoice::Light, true), Theme::Light);
    }

    #[test]
    fn a_tag_hue_follows_the_tag_name() {
        let colors = mocha();
        assert_eq!(tag_hue("Anatomy", colors), tag_hue("anatomy", colors));
        assert_eq!(
            tag_hue("language::verbs", colors),
            tag_hue("verbs", colors)
        );
        assert_ne!(tag_hue("verbs", colors), tag_hue("exam", colors));
        assert_eq!(tag_hue("", colors), colors.mauve);
    }

    #[test]
    fn a_light_tag_chip_pulls_its_hue_toward_the_text() {
        let colors = latte();
        for role in [
            colors.mauve,
            colors.blue,
            colors.teal,
            colors.green,
            colors.peach,
            colors.red,
        ] {
            let chip = blend(colors.base, role, 0.16);
            let ratio = contrast(tag_ink(role, colors), chip);
            assert!(ratio >= 4.5, "a light chip reads {ratio:.2}:1");
            assert_eq!(tag_ink(role, mocha()), role, "dark keeps the accent");
        }
    }

    #[test]
    fn rating_colors_match_the_learning_mockup() {
        assert_eq!(rating_fill(1, Theme::Dark), mocha().red);
        assert_eq!(rating_fill(2, Theme::Dark), mocha().peach);
        assert_eq!(rating_fill(3, Theme::Light), latte().green);
        assert_eq!(rating_fill(4, Theme::Light), latte().blue);
    }

    #[test]
    fn a_deck_hue_follows_the_deck_name() {
        let colors = mocha();
        assert_eq!(deck_hue("Anatomy", colors), deck_hue("anatomy", colors));
        assert_eq!(deck_hue("Über", colors), deck_hue("über", colors));
        assert_eq!(
            deck_hue("rbbk::german", colors),
            deck_hue("german", colors)
        );
        assert_ne!(deck_hue("german", colors), deck_hue("rbbk", colors));
        assert_eq!(deck_hue("", colors), colors.mauve);
    }

    #[test]
    fn latte_rating_labels_use_text_contrast() {
        for code in 1..=4 {
            assert_eq!(rating_label(code, Theme::Light), latte().text);
            assert_eq!(
                rating_label(code, Theme::Dark),
                rating_fill(code, Theme::Dark)
            );
        }
    }

    #[test]
    fn alpha_only_changes_opacity() {
        let faded = alpha(mocha().mauve, 0.16);
        assert_eq!(faded.r, mocha().mauve.r);
        assert_eq!(faded.a, 0.16);
    }

    #[test]
    fn layout_constants_match_the_artboard() {
        assert_eq!(STAGE_WIDTH, 1064.0);
        assert_eq!(STAGE_HEIGHT, 528.0);
        assert_eq!(PROGRESS_WIDTH, 420.0);
        assert_eq!(PROGRESS_HEIGHT, 6.0);
    }

    #[test]
    fn text_roles_match_the_shared_metrics() {
        assert_eq!(TEXT_HEADING.size, 28.0);
        assert_eq!(TEXT_HEADING.weight, 700.0);
        assert_eq!(TEXT_HEADING.line_height, 34.0);
        assert_eq!(TEXT_HEADING.tracking, -0.28);
        assert_eq!(TEXT_SECTION.size, 18.0);
        assert_eq!(TEXT_SECTION.line_height, 21.0);
        assert_eq!(TEXT_LABEL.size, 15.0);
        assert_eq!(TEXT_LABEL.line_height, 19.0);
        assert_eq!(TEXT_CAPTION.size, 13.0);
        assert_eq!(TEXT_CAPTION.line_height, 16.0);
        assert_eq!(TEXT_OVERLINE.size, 11.0);
        assert_eq!(TEXT_OVERLINE.weight, 700.0);
        assert_eq!(TEXT_OVERLINE.tracking, 1.0);
    }

    #[test]
    fn text_style_covers_the_shared_line_height_scale() {
        assert_eq!(text_style(13.0, 400.0), TEXT_CAPTION);
        assert_eq!(text_style(15.0, 600.0), TEXT_LABEL);
        assert_eq!(text_style(18.0, 700.0), TEXT_SECTION);
        assert_eq!(text_style(28.0, 700.0).tracking(-0.28), TEXT_HEADING);
        assert_eq!(text_style(11.0, 700.0).line_height, 14.0);
        assert_eq!(text_style(12.0, 400.0).line_height, 15.0);
        assert_eq!(text_style(14.0, 400.0).size, 14.0);
        assert_eq!(text_style(14.0, 400.0).line_height, 17.0);
        assert_eq!(text_style(24.0, 700.0).line_height, 29.0);
        assert_eq!(text_style(20.0, 400.0).line_height, 25.0);
    }

    #[test]
    fn page_padding_uses_the_dominant_screen_edges() {
        let wide = page_padding(false);
        assert_eq!((wide.0.px(), wide.1.px(), wide.2.px()), (32.0, 40.0, 64.0));
        assert_eq!(wide.0, PAGE_X);
        let narrow = page_padding(true);
        assert_eq!(
            (narrow.0.px(), narrow.1.px(), narrow.2.px()),
            (24.0, 24.0, 48.0)
        );
    }

    #[test]
    fn content_compaction_has_its_own_breakpoint() {
        assert_eq!(CONTENT_COMPACT_WIDTH, 960.0);
        assert!(compact_content(390.0));
        assert!(compact_content(CONTENT_COMPACT_WIDTH));
        assert!(!compact_content(CONTENT_COMPACT_WIDTH + 0.1));
    }

    #[test]
    fn shared_surface_and_control_tokens_stay_on_the_grid() {
        assert_eq!(PANEL_PADDING.px(), Space::SECTION.px());
        assert_eq!(COMPACT_BUTTON_HEIGHT, 36.0);
        for value in [PANEL_PADDING.px(), COMPACT_BUTTON_HEIGHT] {
            assert_eq!(value % 4.0, 0.0);
        }
    }

    #[test]
    fn stage_width_fits_the_window_without_growing_past_desktop() {
        assert_eq!(stage_width(1280.0), STAGE_WIDTH);
        assert_eq!(stage_width(900.0), 900.0 - 2.0 * PAGE_X.px());
        assert_eq!(stage_width(500.0), 500.0 - 2.0 * PAGE_X.px());
        assert_eq!(stage_width(64.0), 0.0);
    }

    #[test]
    fn small_windows_use_the_icon_rail() {
        assert_eq!(visible_nav_width(640.0, NAV_WIDTH), NAV_WIDTH_MIN);
        assert_eq!(
            visible_nav_width(NAV_AUTO_COMPACT_WIDTH, NAV_WIDTH),
            NAV_WIDTH
        );
        assert_eq!(page_width(640.0, NAV_WIDTH), 640.0 - NAV_WIDTH_MIN - 64.0);
        assert_eq!(page_width(64.0, NAV_WIDTH), 0.0);
    }

    #[test]
    fn phone_widths_drop_the_rail_and_keep_the_page_wide() {
        assert!(is_mobile_width(390.0));
        assert!(is_mobile_width(MOBILE_WIDTH - 1.0));
        assert!(!is_mobile_width(MOBILE_WIDTH));

        assert_eq!(visible_nav_width(390.0, NAV_WIDTH), 0.0);
        assert_eq!(page_width(390.0, NAV_WIDTH), 390.0 - 2.0 * PAGE_X.px());
        assert_eq!(
            page_width(640.0, NAV_WIDTH),
            640.0 - NAV_WIDTH_MIN - 2.0 * PAGE_X.px()
        );
    }

    #[test]
    fn bottom_bar_fits_five_finger_sized_tabs() {
        const {
            assert!(
                MOBILE_NAV_HEIGHT - MOBILE_NAV_INSET.px()
                    >= MOBILE_TOUCH_TARGET
            );
            assert!(MOBILE_TOUCH_TARGET >= 44.0);
            assert!(320.0 >= 5.0 * MOBILE_TOUCH_TARGET);
        }
    }

    #[test]
    fn nav_width_stays_between_icons_only_and_a_fifth_wider() {
        assert_eq!(nav_width(0.0), NAV_WIDTH_MIN);
        assert_eq!(nav_width(f32::INFINITY), NAV_WIDTH_MAX);
        assert_eq!(nav_width(NAV_WIDTH), NAV_WIDTH);
        assert_eq!(nav_width(NAV_WIDTH_MIN), NAV_WIDTH_MIN);
        assert_eq!(nav_width(NAV_WIDTH_MAX), NAV_WIDTH_MAX);
        const {
            assert!(NAV_WIDTH <= NAV_WIDTH_MAX / 1.2);
        }
        assert_eq!(NAV_WIDTH_MIN % 4.0, 0.0);
        assert_eq!(NAV_WIDTH_MAX % 4.0, 0.0);
    }

    #[test]
    fn spacing_steps_express_relations_on_a_four_pixel_grid() {
        let steps = [
            Space::INLINE,
            Space::GROUP,
            Space::RELATED,
            Space::BLOCK,
            Space::SECTION,
            Space::GUTTER,
        ];
        for step in steps {
            assert_eq!(step.px() % 4.0, 0.0);
        }
        assert!(
            steps
                .iter()
                .zip(steps.iter().skip(1))
                .all(|(near, far)| near < far)
        );
        for spacing in [PAGE_X, STAGE_PADDING, RATING_GAP] {
            assert!(steps.contains(&spacing), "{spacing:?} is off the scale");
        }
    }

    #[test]
    fn button_geometry_is_shared_and_on_the_four_pixel_grid() {
        assert_eq!(BUTTON_HEIGHT, 44.0);
        assert_eq!(BUTTON_PADDING_X.px(), Space::BLOCK.px());
        assert_eq!(BUTTON_TEXT_SIZE, 14.0);
        for value in [BUTTON_HEIGHT, BUTTON_PADDING_X.px()] {
            assert_eq!(value % 4.0, 0.0);
        }
    }

    #[test]
    fn interval_labels_cover_seconds_days_and_years() {
        assert_eq!(interval_label(-10), "10s");
        assert_eq!(interval_label(-600), "10m");
        assert_eq!(interval_label(6), "6d");
        assert_eq!(interval_label(60), "2mo");
        assert_eq!(interval_label(365), "1y");
    }

    #[test]
    fn placeholders_clear_4_5_to_1_on_both_input_roles() {
        for theme in [Theme::Dark, Theme::Light] {
            let ink = placeholder_color(theme);
            let input = palette(theme).base;
            let raised = palette(theme).surface0;
            assert!(contrast(ink, input) >= 4.5, "{theme:?} on base");
            assert!(contrast(ink, raised) >= 4.5, "{theme:?} on surface0");
        }
    }

    #[test]
    fn keycaps_clear_4_5_to_1_on_the_notch_and_the_sidebar() {
        for theme in [Theme::Dark, Theme::Light] {
            let colors = palette(theme);
            let ink = keycap_ink(colors);
            assert!(contrast(ink, colors.surface1) >= 4.5, "{theme:?} notch");
            assert!(contrast(ink, colors.crust) >= 4.5, "{theme:?} sidebar");
        }
    }

    #[test]
    fn blend_keeps_the_hue_between_its_inputs() {
        let hover = accent_hover(Theme::Dark);
        let press = accent_press(Theme::Dark);
        assert!(hover.r > mocha().mauve.r && hover.b >= mocha().mauve.b);
        assert!(press.r < mocha().mauve.r && press.b < mocha().mauve.b);
        assert_eq!(hover.a, 1.0);
        let close = |left: rune::Color, right: rune::Color| {
            (left.r - right.r).abs() < 0.01
                && (left.g - right.g).abs() < 0.01
                && (left.b - right.b).abs() < 0.01
        };
        assert!(close(
            blend(mocha().mauve, mocha().crust, 0.0),
            mocha().mauve
        ));
        assert!(close(
            blend(mocha().mauve, mocha().crust, 1.0),
            mocha().crust
        ));
    }

    #[test]
    fn control_rims_clear_3_to_1_and_muted_ink_clears_4_5_to_1() {
        let surfaces = [
            (Theme::Dark, mocha().base),
            (Theme::Dark, mocha().mantle),
            (Theme::Light, latte().base),
            (Theme::Light, latte().mantle),
        ];
        for (theme, surface) in surfaces {
            let colors = palette(theme);
            let rim = control_border(colors);
            assert!(contrast(rim, surface) >= 3.0, "{theme:?} rim");
            assert!(
                contrast(colors.mauve, surface) >= 3.0,
                "{theme:?} selected control"
            );
            assert!(
                contrast(muted_ink(colors), surface) >= 4.5,
                "{theme:?} muted ink"
            );
        }
    }

    #[test]
    fn hex_colors_accept_short_and_long_forms() {
        assert_eq!(parse_hex_color("#f38ba8"), Some(mocha().red));
        assert_eq!(parse_hex_color("#fba"), parse_hex_color("#ffbbaa"));
        assert_eq!(parse_hex_color("fba"), parse_hex_color("#ffbbaa"));
        assert_eq!(parse_hex_color("cba6f7"), parse_hex_color("#cba6f7"));
        assert_eq!(parse_hex_color(" #4c4f69 "), Some(latte().text));
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#gggggg"), None);
    }
}
