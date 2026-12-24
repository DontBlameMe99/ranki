use ranki_model::ThemeChoice;
use ranki_model::num::u16_from_f32_saturating;
use rune::color::{hex, srgb_decode, srgb_encode};
use rune::tok::TextStyle;
use rune::{Color, El};
use std::sync::LazyLock;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    Amoled,
    Dark,
    Light,
}
impl Theme {
    #[must_use]
    pub const fn is_dark(self) -> bool {
        !matches!(self, Self::Light)
    }
    #[must_use]
    pub const fn amoled(self, enabled: bool) -> Self {
        if enabled && matches!(self, Self::Dark) {
            Self::Amoled
        } else {
            self
        }
    }
}
#[must_use]
pub const fn resolve_theme(system_dark: bool, choice: ThemeChoice) -> Theme {
    let dark = match choice {
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
        ThemeChoice::System => system_dark,
    };
    if dark { Theme::Dark } else { Theme::Light }
}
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
#[must_use]
pub fn accent_hover(theme: Theme) -> Color {
    let colors = palette(theme);
    match theme {
        Theme::Amoled | Theme::Dark => blend(colors.mauve, h("#ffffff"), 0.12),
        Theme::Light => blend(colors.mauve, colors.text, 0.12),
    }
}
#[must_use]
pub fn accent_press(theme: Theme) -> Color {
    let colors = palette(theme);
    blend(colors.mauve, colors.crust, 0.14)
}
#[must_use]
pub fn danger_hover(theme: Theme) -> Color {
    blend(palette(theme).red, h("#ffffff"), 0.12)
}
#[must_use]
pub fn danger_press(theme: Theme) -> Color {
    let colors = palette(theme);
    blend(colors.red, colors.crust, 0.14)
}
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
    #[must_use]
    pub fn ink(self) -> Color {
        accent_ink(self.theme)
    }
}
#[must_use]
pub fn placeholder_color(theme: Theme) -> Color {
    match theme {
        Theme::Amoled | Theme::Dark => mocha().subtext,
        Theme::Light => {
            static LIGHT: OnceLock<Color> = OnceLock::new();
            *LIGHT.get_or_init(|| h("#545869"))
        }
    }
}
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
#[must_use]
pub fn muted_ink(colors: Palette) -> Color {
    static LIGHT_INK: OnceLock<Color> = OnceLock::new();
    if srgb_encode(colors.base.r) > 0.5 {
        *LIGHT_INK.get_or_init(|| h("#5c5f77"))
    } else {
        colors.subtext
    }
}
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
#[must_use]
pub fn queue_text(code: u8, theme: Theme) -> Color {
    match (theme, code) {
        (Theme::Light, 2) => latte().text,
        _ => queue_color(code, theme),
    }
}
const DECK_HUES: u32 = 6;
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
#[must_use]
pub fn tag_hue(name: &str, colors: Palette) -> Color {
    deck_hue(name, colors)
}
#[must_use]
pub fn tag_ink(hue: Color, colors: Palette) -> Color {
    if srgb_encode(colors.base.r) > 0.5 {
        blend(hue, colors.text, 0.7)
    } else {
        hue
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarScale {
    peak_height: f32,
    min_height: f32,
}
impl BarScale {
    #[must_use]
    pub const fn new(peak_height: f32, min_height: f32) -> Self {
        Self {
            peak_height,
            min_height,
        }
    }
    #[must_use]
    pub fn height(self, count: usize, peak: usize) -> f32 {
        if peak == 0 || count == 0 {
            return self.min_height;
        }
        let filled = u16::try_from(count).unwrap_or(u16::MAX);
        let top = u16::try_from(peak).unwrap_or(u16::MAX);
        (self.peak_height * f32::from(filled) / f32::from(top))
            .round()
            .max(self.min_height)
    }
}
pub const FONT_FAMILY: &str = "Inter";
pub const MONO_FAMILY: &str = "JetBrains Mono";
pub const TEXT_HEADING: TextStyle =
    TextStyle::new(28.0, 700.0).lh(34.0).tracking(-0.28);
pub const TEXT_SECTION: TextStyle = TextStyle::new(18.0, 700.0).lh(21.0);
pub const TEXT_LABEL: TextStyle = TextStyle::new(15.0, 600.0).lh(19.0);
pub const TEXT_CAPTION: TextStyle = TextStyle::new(13.0, 400.0).lh(16.0);
pub const TEXT_OVERLINE: TextStyle = TextStyle::new(11.0, 700.0).tracking(1.0);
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
pub const BUTTON_HEIGHT: f32 = 44.0;
pub const BUTTON_PADDING_X: Space = Space::BLOCK;
pub const BUTTON_TEXT_SIZE: f32 = 14.0;
pub const PANEL_PADDING: Space = Space::SECTION;
pub const COMPACT_BUTTON_HEIGHT: f32 = 36.0;
pub const NAV_WIDTH: f32 = 232.0;
pub const NAV_WIDTH_MIN: f32 = 72.0;
pub const NAV_WIDTH_MAX: f32 = 280.0;
pub const NAV_AUTO_COMPACT_WIDTH: f32 = 840.0;
pub const MOBILE_WIDTH: f32 = 640.0;
pub const MOBILE_NAV_HEIGHT: f32 = 64.0;
pub const MOBILE_NAV_INSET: Space = Space::GROUP;
pub const MOBILE_TOUCH_TARGET: f32 = 44.0;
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
pub const CONTENT_COMPACT_WIDTH: f32 = 960.0;
pub const COUNT_COLUMN_WIDTH: f32 = 72.0;
pub const ACTION_COLUMN_WIDTH: f32 = 120.0;
#[must_use]
pub const fn nav_width(width: f32) -> f32 {
    width.clamp(NAV_WIDTH_MIN, NAV_WIDTH_MAX)
}
#[must_use]
pub const fn page_padding(compact: bool) -> (Space, Space, Space) {
    if compact {
        (Space::SECTION, Space::SECTION, Space::units(12))
    } else {
        (PAGE_X, Space::units(10), Space::units(16))
    }
}
#[must_use]
pub const fn compact_content(width: f32) -> bool {
    width <= CONTENT_COMPACT_WIDTH
}
#[must_use]
pub const fn is_mobile_width(viewport_width: f32) -> bool {
    viewport_width < MOBILE_WIDTH
}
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
#[must_use]
pub fn page_width(viewport_width: f32, nav_width: f32) -> f32 {
    (viewport_width
        - visible_nav_width(viewport_width, nav_width)
        - PAGE_X.times(2).px())
    .max(0.0)
}
#[must_use]
pub fn stage_width(viewport_width: f32) -> f32 {
    (viewport_width - PAGE_X.times(2).px()).clamp(0.0, STAGE_WIDTH)
}
#[must_use]
pub fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}
#[must_use]
pub fn preview_label(interval: i32) -> String {
    if interval == 0 {
        String::from("(end)")
    } else {
        interval_label(interval)
    }
}
#[must_use]
pub fn interval_label(interval: i32) -> String {
    if interval < 0 {
        let seconds = interval.unsigned_abs();
        if seconds < 60 {
            format!("{seconds}s")
        } else {
            format!("{}m", seconds.div_euclid(60))
        }
    } else if interval < 30 {
        format!("{interval}d")
    } else if interval < 365 {
        format!("{}mo", interval.div_euclid(30))
    } else {
        format!("{}y", interval.div_euclid(365))
    }
}

pub const BORDER_WIDTH: f32 = 1.0;
pub const OVERLAY_BORDER_WIDTH: f32 = 2.5;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    Mark,
    Chip,
    Control,
    Panel,
    Sheet,
    Stage,
    Pill,
}
impl Rounding {
    #[must_use]
    pub const fn px(self) -> f32 {
        match self {
            Self::Mark => 4.0,
            Self::Chip => 8.0,
            Self::Control => 12.0,
            Self::Panel => 20.0,
            Self::Sheet => 24.0,
            Self::Stage => 32.0,
            Self::Pill => 1000.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    TopAndBottom,
    None,
}
impl Edge {
    const fn widths(self) -> [f32; 4] {
        match self {
            Self::Top => [BORDER_WIDTH, 0.0, 0.0, 0.0],
            Self::Bottom => [0.0, 0.0, BORDER_WIDTH, 0.0],
            Self::TopAndBottom => [BORDER_WIDTH, 0.0, BORDER_WIDTH, 0.0],
            Self::None => [0.0; 4],
        }
    }
}
pub trait Bordered: Sized {
    #[must_use]
    fn rounded(self, step: Rounding) -> Self;
    #[must_use]
    fn clipped(self, step: Rounding) -> Self;
    #[must_use]
    fn rim(self, color: Color) -> Self;
    #[must_use]
    fn rim_on(self, edge: Edge, color: Color) -> Self;
}
impl Bordered for El {
    fn rounded(self, step: Rounding) -> Self {
        self.radius(step.px())
    }
    fn clipped(self, step: Rounding) -> Self {
        self.clip_rounded(step.px())
    }
    fn rim(self, color: Color) -> Self {
        self.border(BORDER_WIDTH, color)
    }
    fn rim_on(self, edge: Edge, color: Color) -> Self {
        self.border_sides(edge.widths(), color)
    }
}

const UNIT: f32 = 4.0;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Space(u16);
impl Space {
    pub const NONE: Self = Self(0);
    pub const INLINE: Self = Self(1);
    pub const GROUP: Self = Self(2);
    pub const RELATED: Self = Self(3);
    pub const BLOCK: Self = Self(4);
    pub const SECTION: Self = Self(6);
    pub const GUTTER: Self = Self(8);
    #[must_use]
    pub const fn units(units: u16) -> Self {
        Self(units)
    }
    #[must_use]
    pub const fn times(self, times: u16) -> Self {
        Self(self.0.saturating_mul(times))
    }
    #[must_use]
    pub const fn px(self) -> f32 {
        self.0 as f32 * UNIT
    }
    #[must_use]
    pub fn nearest(px: f32) -> Self {
        let units = (px.max(0.0) / UNIT).round().min(f32::from(u16::MAX));
        Self(u16_from_f32_saturating(units))
    }
}
impl From<Space> for f32 {
    fn from(space: Space) -> Self {
        space.px()
    }
}
pub trait Pad: Sized {
    #[must_use]
    fn pad(self, space: Space) -> Self;
    #[must_use]
    fn pad_x(self, space: Space) -> Self;
    #[must_use]
    fn pad_y(self, space: Space) -> Self;
    #[must_use]
    fn pad_t(self, space: Space) -> Self;
    #[must_use]
    fn pad_b(self, space: Space) -> Self;
    #[must_use]
    fn pad_l(self, space: Space) -> Self;
    #[must_use]
    fn pad_r(self, space: Space) -> Self;
    #[must_use]
    fn gap_by(self, space: Space) -> Self;
    #[must_use]
    fn margin_t(self, space: Space) -> Self;
    #[must_use]
    fn margin_b(self, space: Space) -> Self;
    #[must_use]
    fn margin_r(self, space: Space) -> Self;
}
impl Pad for El {
    fn pad(self, space: Space) -> Self {
        self.padding(space.px())
    }
    fn pad_x(self, space: Space) -> Self {
        self.px(space.px())
    }
    fn pad_y(self, space: Space) -> Self {
        self.py(space.px())
    }
    fn pad_t(self, space: Space) -> Self {
        self.pt(space.px())
    }
    fn pad_b(self, space: Space) -> Self {
        self.pb(space.px())
    }
    fn pad_l(self, space: Space) -> Self {
        self.pl(space.px())
    }
    fn pad_r(self, space: Space) -> Self {
        self.pr(space.px())
    }
    fn gap_by(self, space: Space) -> Self {
        self.gap(space.px())
    }
    fn margin_t(self, space: Space) -> Self {
        self.mt(space.px())
    }
    fn margin_b(self, space: Space) -> Self {
        self.mb(space.px())
    }
    fn margin_r(self, space: Space) -> Self {
        self.mr(space.px())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorSwatch {
    pub name: &'static str,
    /// CSS value written into card markup; inherit clears an override.
    pub hex: &'static str,
    pub color: Option<Color>,
}
const MOCHA_HEXES: [(&str, &str); 9] = [
    ("Default", "inherit"),
    ("Text", "#cdd6f4"),
    ("Mauve", "#cba6f7"),
    ("Red", "#f38ba8"),
    ("Peach", "#fab387"),
    ("Yellow", "#f9e2af"),
    ("Green", "#a6e3a1"),
    ("Teal", "#94e2d5"),
    ("Blue", "#89b4fa"),
];
const LATTE_HEXES: [(&str, &str); 9] = [
    ("Default", "inherit"),
    ("Text", "#4c4f69"),
    ("Mauve", "#8839ef"),
    ("Red", "#d20f39"),
    ("Peach", "#fe640b"),
    ("Yellow", "#e5c890"),
    ("Green", "#40a02b"),
    ("Teal", "#179299"),
    ("Blue", "#1e66f5"),
];
fn swatches(hexes: &[(&'static str, &'static str); 9]) -> [ColorSwatch; 9] {
    hexes.map(|(name, hex)| ColorSwatch {
        name,
        hex,
        color: if hex == "inherit" {
            None
        } else {
            parse_hex_color(hex)
        },
    })
}
static MOCHA_SWATCHES: LazyLock<[ColorSwatch; 9]> =
    LazyLock::new(|| swatches(&MOCHA_HEXES));
static LATTE_SWATCHES: LazyLock<[ColorSwatch; 9]> =
    LazyLock::new(|| swatches(&LATTE_HEXES));
#[must_use]
pub fn card_colors(theme: Theme) -> &'static [ColorSwatch] {
    match theme {
        Theme::Amoled | Theme::Dark => &MOCHA_SWATCHES[..],
        Theme::Light => &LATTE_SWATCHES[..],
    }
}
