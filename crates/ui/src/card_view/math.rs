use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::{Arc, OnceLock},
};

use latex_rust::{
    Color, Dim, MathFont, MathStyle, SvgOptions, layout_with_em_size_pt, parse,
    render_svg_with_metrics,
};
use ranki_math::NEW_COMPUTER_MODERN_MATH_OTF;
use rune::{Color as RuneColor, El, ImageCache, TextStyle, text};

use super::content::MathKind;
use crate::theme::Pad;
use crate::theme::Space;

const CACHE_LIMIT: usize = 96;
const PT_PER_PX: f64 = 72.0 / 96.0;
const RASTER_SIZE: f32 = 32.0;
// KaTeX sets math at 1.21em so its x-height meets the surrounding text.
const MATH_EM: f32 = 1.21;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MathKey {
    source: String,
    display: bool,
}

#[derive(Clone, Debug)]
pub(super) struct CachedMath {
    svg: Arc<[u8]>,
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

fn key(source: &str, kind: MathKind) -> MathKey {
    MathKey {
        source: source.to_owned(),
        display: kind == MathKind::Block,
    }
}

pub(super) fn prepare(source: &str, kind: MathKind) -> Option<CachedMath> {
    let size = rounded_size(RASTER_SIZE);
    if size == 0 || source.trim().is_empty() {
        return None;
    }
    let cache_key = key(source, kind);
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

#[must_use]
pub(super) fn fitted_element(
    images: Option<&ImageCache>,
    prepared: &PreparedMath,
    source: &str,
    kind: MathKind,
    color: RuneColor,
    style: TextStyle,
    max_width: f32,
    scale: f32,
) -> El {
    let cached = prepared.get(source, kind).or_else(|| {
        CACHE
            .with(|cache| cache.borrow().items.get(&key(source, kind)).cloned())
    });
    cached
        .and_then(|cached| {
            image_element(images, &cached, color, style, max_width, scale)
        })
        .unwrap_or_else(|| fallback_text(source, color, style, max_width))
}

fn text_baseline(style: TextStyle) -> f32 {
    let (ascent, descent) =
        rune::text::primary_extents(style).unwrap_or((0.8, 0.2));
    let ascent = (ascent * style.size).round();
    let descent = (descent.abs() * style.size).round();
    ascent + ((style.line_px() - (ascent + descent)) * 0.5).floor()
}

fn fitted_box(
    cached: &CachedMath,
    style: TextStyle,
    max_width: f32,
) -> (f32, f32, f32) {
    let scale = style.size * MATH_EM / RASTER_SIZE;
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
    scale: f32,
) -> Option<El> {
    let images = images?;
    let (width, height, offset) = fitted_box(cached, style, max_width);
    let pixels = images
        .load_scaled(Arc::clone(&cached.svg), width.max(height), scale)
        .pixels()
        .clone();
    Some(
        rune::el()
            .size(width, height)
            .margin_t(Space::nearest(offset))
            .pixels_fit(&pixels, rune::SurfaceFit::Fit)
            .pixels_tint(color),
    )
}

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
