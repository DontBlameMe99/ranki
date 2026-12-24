use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::{Arc, Mutex, OnceLock},
};

use latex_rust::{
    Color, Dim, MathFont, MathStyle, SvgOptions, layout_with_em_size_pt, parse,
    render_svg_with_metrics,
};
use ranki_math::NEW_COMPUTER_MODERN_MATH_OTF;
use rune::text::primary_extents;
use rune::{Color as RuneColor, El, ImageCache, InlineImage, TextStyle, text};

use super::content::MathKind;
use crate::theme::Pad;
use crate::theme::Space;

const CACHE_LIMIT: usize = 96;
const PT_PER_PX: f64 = 72.0 / 96.0;
const RASTER_SIZE: f32 = 32.0;
const RASTER_SIZE_PX: u32 = 32;
// KaTeX sets math at 1.21em so its x-height meets the surrounding text.
const MATH_EM: f32 = 1.21;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MathKey {
    source: String,
    display: bool,
}

type TintMap = HashMap<[u32; 4], Arc<[u8]>>;

#[derive(Clone, Debug, Default)]
struct TintCache(Arc<Mutex<TintMap>>);

impl TintCache {
    fn get(&self, key: &[u32; 4]) -> Option<Arc<[u8]>> {
        self.0.lock().ok()?.get(key).cloned()
    }

    fn insert(&self, key: [u32; 4], svg: Arc<[u8]>) {
        if let Ok(mut tints) = self.0.lock() {
            tints.insert(key, svg);
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct CachedMath {
    svg: Arc<[u8]>,
    width: f32,
    height: f32,
    baseline: f32,
    tints: TintCache,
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
        let cache_key = key(source, kind);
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
            .get(&key(source, kind))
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

fn key(source: &str, kind: MathKind) -> MathKey {
    MathKey {
        source: source.to_owned(),
        display: kind == MathKind::Block,
    }
}

pub(super) fn prepare(source: &str, kind: MathKind) -> Option<CachedMath> {
    if source.trim().is_empty() {
        return None;
    }
    let cache_key = key(source, kind);
    let hit = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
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
    let em_size =
        Dim::parse(&format!("{:.3}", f64::from(RASTER_SIZE_PX) * PT_PER_PX));
    let style = if kind == MathKind::Block {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let boxed = layout_with_em_size_pt(&ast, font, style, &em_size).ok()?;
    let svg_pt = Dim::parse(&format!("{:.3}", f64::from(RASTER_SIZE)));
    let rendered = render_svg_with_metrics(
        &boxed,
        font,
        &SvgOptions {
            font_size_pt: svg_pt,
            color: Color::rgb(u8::MAX, u8::MAX, u8::MAX),
            ..SvgOptions::default()
        },
    )
    .ok()?;
    let cached = CachedMath {
        svg: Arc::from(rendered.svg.into_bytes()),
        width: dim_value(&rendered.width_pt),
        height: dim_value(&rendered.height_pt),
        baseline: dim_value(&rendered.baseline_pt),
        tints: TintCache::default(),
    };

    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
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

pub(super) struct MathView<'a> {
    images: Option<&'a ImageCache>,
    prepared: &'a PreparedMath,
    source: &'a str,
    kind: MathKind,
    color: RuneColor,
    style: TextStyle,
    max_width: f32,
    scale: f32,
}

impl<'a> MathView<'a> {
    pub(super) const fn new(
        images: Option<&'a ImageCache>,
        prepared: &'a PreparedMath,
        source: &'a str,
    ) -> Self {
        Self {
            images,
            prepared,
            source,
            kind: MathKind::Text,
            color: RuneColor::BLACK,
            style: TextStyle::new(16.0, 400.0),
            max_width: f32::INFINITY,
            scale: 1.0,
        }
    }

    pub(super) const fn kind(mut self, kind: MathKind) -> Self {
        self.kind = kind;
        self
    }

    pub(super) const fn color(mut self, color: RuneColor) -> Self {
        self.color = color;
        self
    }

    pub(super) const fn font(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub(super) const fn width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    pub(super) const fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
    pub(super) fn build(self) -> El {
        let cached = cached_math(self.prepared, self.source, self.kind);
        if let Some(entry) = cached
            && let Some(element) = self.image_element(&entry)
        {
            return element;
        }
        self.fallback()
    }

    fn image_element(&self, cached: &CachedMath) -> Option<El> {
        let images = self.images?;
        let (width, height, baseline) =
            fitted_box(cached, self.style, self.max_width);
        let pixels = images
            .load_scaled(Arc::clone(&cached.svg), width.max(height), self.scale)
            .pixels()
            .clone();
        Some(
            rune::el()
                .size(width, height)
                .margin_t(Space::nearest(text_baseline(self.style) - baseline))
                .pixels_fit(&pixels, rune::SurfaceFit::Fit)
                .pixels_tint(self.color),
        )
    }

    pub(super) fn inline_image(self) -> Option<InlineImage> {
        let images = self.images?;
        let cached = cached_math(self.prepared, self.source, self.kind)?;
        let (width, height, baseline) =
            fitted_box(&cached, self.style, self.max_width);
        let svg = tinted_svg(&cached, self.color);
        let pixels = images
            .load_scaled(svg, width.max(height), self.scale)
            .pixels()
            .clone();
        Some(
            InlineImage::new(
                pixels,
                width,
                baseline,
                (height - baseline).max(0.0),
            )
            .label(self.source),
        )
    }

    fn fallback(&self) -> El {
        let written = text(self.source.to_owned())
            .font(self.style.italic())
            .color(self.color)
            .wrap_anywhere();
        if self.max_width.is_finite() && self.max_width > 0.0 {
            written.max_w(self.max_width)
        } else {
            written
        }
    }
}

fn cached_math(
    prepared: &PreparedMath,
    source: &str,
    kind: MathKind,
) -> Option<CachedMath> {
    prepared
        .get(source, kind)
        .or_else(|| cached_global(&key(source, kind)))
}

fn cached_global(key: &MathKey) -> Option<CachedMath> {
    CACHE.with(|cache| cache.borrow().items.get(key).cloned())
}

fn tinted_svg(cached: &CachedMath, color: RuneColor) -> Arc<[u8]> {
    let key = [
        color.r.to_bits(),
        color.g.to_bits(),
        color.b.to_bits(),
        color.a.to_bits(),
    ];
    if let Some(svg) = cached.tints.get(&key) {
        return svg;
    }
    let hex = color.hex();
    let color = hex.get(..7).unwrap_or(&hex);
    let source = String::from_utf8_lossy(&cached.svg);
    let svg: Arc<[u8]> = source.replace("#ffffff", color).into_bytes().into();
    cached.tints.insert(key, Arc::clone(&svg));
    svg
}

fn text_baseline(style: TextStyle) -> f32 {
    let (ascent, descent) = primary_extents(style).unwrap_or((0.8, 0.2));
    let ascent_px = (ascent * style.size).round();
    let descent_px = (descent.abs() * style.size).round();
    ascent_px + ((style.line_px() - (ascent_px + descent_px)) * 0.5).floor()
}

fn fitted_box(
    cached: &CachedMath,
    style: TextStyle,
    max_width: f32,
) -> (f32, f32, f32) {
    let base_scale = style.size * MATH_EM / RASTER_SIZE;
    let natural = cached.width * base_scale;
    let scale =
        if max_width.is_finite() && max_width > 0.0 && natural > max_width {
            base_scale * (max_width / natural)
        } else {
            base_scale
        };
    let height = cached.height * scale;
    let baseline = cached.baseline * scale;
    (cached.width * scale, height, baseline)
}
#[cfg(test)]
mod tests {
    use rune::Color as RuneColor;

    use super::{CachedMath, TintCache, tinted_svg};

    #[test]
    fn an_inline_math_raster_uses_the_text_color() {
        let cached = CachedMath {
            svg: r##"<g fill="#ffffff" stroke="#ffffff"></g>"##
                .as_bytes()
                .into(),
            width: 1.0,
            height: 1.0,
            baseline: 1.0,
            tints: TintCache::default(),
        };
        let svg = tinted_svg(
            &cached,
            RuneColor {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
        );
        let text = String::from_utf8_lossy(&svg);
        assert!(text.contains(r##"fill="#ff0000""##), "{text}");
        assert!(text.contains(r##"stroke="#ff0000""##), "{text}");
        assert!(!text.contains("#ffffff"), "{text}");
    }
}
