//! Typeset `MathJax` expressions with a native TeX renderer.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::{Arc, OnceLock},
};

use latex_rust::{
    Color, Dim, MathFont, MathStyle, PngBackground, PngOptions,
    layout_with_em_size_pt, parse, render_png,
};
use ranki_math::NEW_COMPUTER_MODERN_MATH_OTF;
use rune::{Color as RuneColor, El, ImageCache, TextStyle, text};

use super::content::MathKind;
use crate::theme::Pad;
use crate::theme::Space;

const CACHE_LIMIT: usize = 96;
const RASTER_DPI: i64 = 288;
const PT_PER_PX: f64 = 72.0 / 96.0;
/// Math is rasterized at one canonical size and scaled when drawn. Keeping the
/// raster independent of the stage size lets every card side be prepared once.
const RASTER_SIZE: f32 = 32.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MathKey {
    source: String,
    size_px: u32,
    display: bool,
}

#[derive(Clone, Debug)]
pub(super) struct CachedMath {
    png: Arc<[u8]>,
    width: f32,
    height: f32,
    baseline: f32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct PreparedMath {
    entries: Arc<HashMap<MathKey, Option<CachedMath>>>,
}

#[derive(Default)]
pub(super) struct MathPreparer {
    entries: HashMap<MathKey, Option<CachedMath>>,
}

impl MathPreparer {
    pub(super) fn prepare(&mut self, source: &str, kind: MathKind) {
        let cache_key = key(source, kind, rounded_size(RASTER_SIZE));
        if let Entry::Vacant(entry) = self.entries.entry(cache_key) {
            let _ = entry.insert(prepare(source, kind));
        }
    }

    pub(super) fn finish(self) -> PreparedMath {
        PreparedMath {
            entries: Arc::new(self.entries),
        }
    }
}

impl PreparedMath {
    fn get(&self, source: &str, kind: MathKind) -> Option<CachedMath> {
        self.entries
            .get(&key(source, kind, rounded_size(RASTER_SIZE)))
            .and_then(Option::as_ref)
            .cloned()
    }

    #[cfg(test)]
    pub(super) fn holds(&self, source: &str, kind: MathKind) -> bool {
        self.get(source, kind).is_some()
    }
}

#[derive(Default)]
struct MathCache {
    items: HashMap<MathKey, CachedMath>,
    order: VecDeque<MathKey>,
}

thread_local! {
    static CACHE: RefCell<MathCache> = RefCell::new(MathCache::default());
}

fn font() -> Option<&'static MathFont> {
    static FONT: OnceLock<Option<MathFont>> = OnceLock::new();
    FONT.get_or_init(|| MathFont::from_bytes(NEW_COMPUTER_MODERN_MATH_OTF).ok())
        .as_ref()
}

fn dim_value(dim: &Dim) -> f32 {
    f32::from_bits(dim.to_ieee32_bits())
}

fn rounded_size(size_px: f32) -> u32 {
    if !size_px.is_finite() || size_px < 1.0 {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "size is finite and positive"
    )]
    let rounded = size_px.round() as u32;
    rounded
}

fn key(source: &str, kind: MathKind, size: u32) -> MathKey {
    MathKey {
        source: source.to_owned(),
        size_px: size,
        display: kind == MathKind::Block,
    }
}

/// Rasterizes one expression at the canonical size and keeps the 96 newest
/// results. The glyphs are white so the view can tint them per text run.
pub(super) fn prepare(source: &str, kind: MathKind) -> Option<CachedMath> {
    render(source, kind, RASTER_SIZE)
}

fn render(source: &str, kind: MathKind, size_px: f32) -> Option<CachedMath> {
    let size = rounded_size(size_px);
    if size == 0 || source.trim().is_empty() {
        return None;
    }
    let cache_key = key(source, kind, size);
    let hit = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let hit = cache.items.get(&cache_key).cloned();
        if hit.is_some() {
            cache.order.retain(|item| item != &cache_key);
            cache.order.push_back(cache_key.clone());
        }
        hit
    });
    if hit.is_some() {
        return hit;
    }

    let font = font()?;
    let ast = parse(&ranki_math::for_renderer(source)).ok()?;
    let em_size = Dim::parse(&format!("{:.3}", f64::from(size) * PT_PER_PX));
    let style = if kind == MathKind::Block {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let boxed = layout_with_em_size_pt(&ast, font, style, &em_size).ok()?;
    let options = PngOptions {
        font_size_pt: em_size,
        dpi: Dim::from_i64(RASTER_DPI),
        color: Color::rgb(u8::MAX, u8::MAX, u8::MAX),
        background: PngBackground::Transparent,
        display: kind == MathKind::Block,
    };
    let png = render_png(&boxed, font, &options).ok()?;
    let size_f = f32::from(u16::try_from(size).unwrap_or(u16::MAX));
    let cached = CachedMath {
        png: Arc::from(png),
        width: dim_value(&boxed.width) * size_f,
        height: (dim_value(&boxed.height) + dim_value(&boxed.depth)) * size_f,
        baseline: dim_value(&boxed.height) * size_f,
    };

    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache
            .items
            .insert(cache_key.clone(), cached.clone())
            .is_none()
        {
            cache.order.push_back(cache_key);
        }
        while cache.order.len() > CACHE_LIMIT
            && let Some(oldest) = cache.order.pop_front()
        {
            let _ = cache.items.remove(&oldest);
        }
    });
    Some(cached)
}

/// Draws a prepared expression that never grows wider than `max_width`, so a
/// long equation shrinks to fit the panel it is drawn in.
#[must_use]
pub(super) fn fitted_element(
    images: Option<&ImageCache>,
    prepared: &PreparedMath,
    source: &str,
    kind: MathKind,
    color: RuneColor,
    style: TextStyle,
    max_width: f32,
) -> El {
    let cached = prepared.get(source, kind).or_else(|| {
        CACHE.with(|cache| {
            cache
                .borrow()
                .items
                .get(&key(source, kind, rounded_size(RASTER_SIZE)))
                .cloned()
        })
    });
    cached
        .and_then(|cached| {
            image_element(images, &cached, color, style, max_width)
        })
        .unwrap_or_else(|| fallback_text(source, color, style, max_width))
}

#[cfg(test)]
pub(super) fn prepared_element(
    images: Option<&ImageCache>,
    prepared: &PreparedMath,
    source: &str,
    kind: MathKind,
    color: RuneColor,
    style: TextStyle,
) -> Option<El> {
    image_element(
        images,
        &prepared.get(source, kind)?,
        color,
        style,
        f32::INFINITY,
    )
}

/// Where the baseline of one line of `style` text sits, measured from the top
/// of its line box. Rune centres the font's extent in the line height, so the
/// gap above the extent is half of what the line height leaves over.
fn text_baseline(style: TextStyle) -> f32 {
    let (ascent, descent) =
        rune::text::primary_extents(style).unwrap_or((0.8, 0.2));
    let ascent = (ascent * style.size).round();
    let descent = (descent.abs() * style.size).round();
    ascent + ((style.line_px() - (ascent + descent)) * 0.5).floor()
}

/// Width, height, and top offset of one expression drawn at `style.size`,
/// scaled down as a whole when its width would pass `max_width`.
///
/// The offset drops the picture so its own baseline lands on the text
/// baseline, which keeps an equation level with the words beside it.
fn fitted_box(
    cached: &CachedMath,
    style: TextStyle,
    max_width: f32,
) -> (f32, f32, f32) {
    let scale = style.size / RASTER_SIZE;
    let natural = cached.width * scale;
    let scale =
        if max_width.is_finite() && max_width > 0.0 && natural > max_width {
            scale * (max_width / natural)
        } else {
            scale
        };
    let height = cached.height * scale;
    let baseline = cached.baseline * scale;
    (
        cached.width * scale,
        height,
        text_baseline(style) - baseline,
    )
}

fn image_element(
    images: Option<&ImageCache>,
    cached: &CachedMath,
    color: RuneColor,
    style: TextStyle,
    max_width: f32,
) -> Option<El> {
    let images = images?;
    let (width, height, offset) = fitted_box(cached, style, max_width);
    let pixels = images.load(Arc::clone(&cached.png)).pixels().clone();
    Some(
        rune::el()
            .size(width, height)
            .margin_t(Space::nearest(offset))
            .pixels_fit(&pixels, rune::SurfaceFit::Fit)
            .pixels_tint(color),
    )
}

/// The expression as written, for math this renderer cannot typeset. It wraps
/// inside `max_width` so the card keeps the source readable instead of cutting
/// it off at the sides.
fn fallback_text(
    source: &str,
    color: RuneColor,
    style: TextStyle,
    max_width: f32,
) -> El {
    let written = text(source.to_owned())
        .font(style.italic())
        .color(color)
        .wrap_anywhere();
    if max_width.is_finite() && max_width > 0.0 {
        written.max_w(max_width)
    } else {
        written
    }
}

#[cfg(test)]
mod tests {
    use super::{MathKind, render};
    use latex_rust::Dim;
    use rune::TextStyle;

    #[test]
    fn renders_anki_math_commands() {
        for source in [
            r"\mathbb{x}",
            r"\subseteq",
            r"\frac{a+b}{c}",
            r"\sqrt{x_1}",
            r"\sum_{i=1}^n i",
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"\text{bold}",
            r"a \space b",
            r"a \cdot b",
            r"a \odot b",
            r"3 \bmod 4",
            r"3 \pmod{4}",
            r"\lbrace x \rbrace",
            r"\operatorname*{argmax}_x",
        ] {
            let rendered = render(source, MathKind::Inline, 32.0);
            assert!(rendered.is_some(), "{source} must render");
            let rendered = rendered.expect("rendered math");
            assert!(rendered.width > 0.0, "{source} must have width");
            assert!(rendered.height > 0.0, "{source} must have height");
            assert!(!rendered.png.is_empty(), "{source} must have pixels");
        }
    }

    #[test]
    fn unsupported_math_falls_back() {
        let rendered =
            render(r"\unsupportedcommand{x}", MathKind::Inline, 32.0);
        assert!(rendered.is_none());
    }

    #[test]
    fn dimension_values_are_readable() {
        assert_eq!(super::dim_value(&Dim::one()), 1.0);
    }

    #[test]
    fn a_wide_expression_shrinks_into_its_panel() {
        let cached = render(
            r"f(-x) = -2(-x)^3 + (-x) - 1 = 2x^3 + x - 1",
            MathKind::Block,
            32.0,
        )
        .expect("wide math renders");
        let style = TextStyle::new(20.0, 400.0);
        let natural = super::fitted_box(&cached, style, f32::INFINITY);
        assert!(
            (natural.0 - cached.width * 20.0 / 32.0).abs() < 0.01,
            "unbounded math keeps its size: {natural:?}"
        );
        let (width, height, _) = super::fitted_box(&cached, style, 255.0);
        assert!(
            (width - 255.0).abs() < 0.01,
            "math takes the width it is given: {width}"
        );
        let ratio = natural.0 / natural.1;
        assert!(
            (width / height - ratio).abs() < 0.01,
            "the scaled expression keeps its shape: {height}"
        );
        assert!(height < natural.1, "the fitted math is shorter too");
    }
}
