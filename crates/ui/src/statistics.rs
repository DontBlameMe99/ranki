//! Statistics screen: review activity, forecast, and card counts.

mod aggregate;
mod forecast;
mod heatmap;
mod refresh;
mod summary;

use std::str::from_utf8;

use ranki_model::DeckStats;
use rune::{Cx, El, ScrollSpec, col, el, row, text};

use crate::{
    app::State as AppState,
    components,
    theme::{self, Palette, SPACE_GROUP, SPACE_SECTION},
};

use self::refresh::PendingResult;

pub use self::aggregate::Statistics;
pub use self::refresh::{handle, poll_with_tx, refresh, refresh_now};

/// Side padding inside a statistics card.
const CARD_PADDING_X: f32 = 29.0;
/// Top and bottom padding inside a statistics card.
const CARD_PADDING_Y: f32 = 25.0;

/// Cached statistics for the screen.
#[derive(Default)]
pub struct State {
    /// Collection stamp the cached statistics were built from.
    pub built_at: i64,
    /// Anki day boundary the cache was built for.
    pub next_day_at: i64,
    /// Collection creation time, used to date heatmap days.
    pub collection_start: i64,
    pub stats: Statistics,
    pub forecast: Vec<usize>,
    pub totals: DeckStats,
    pub error: Option<String>,
    pub hover: Option<i64>,
    /// Generation of the newest refresh, used to drop late background reads.
    pub generation: u64,
    /// Whether a background snapshot is still in flight.
    pub pending: bool,
    /// Scroller width the heatmap was last aligned to the current week at.
    /// 0 means it still owes an alignment for the next measured width.
    pub heatmap_aligned_width: f32,
    result: PendingResult,
}

impl State {
    pub const fn mark_stale(&mut self) {
        self.built_at = 0;
        self.next_day_at = 0;
        self.generation = self.generation.wrapping_add(1);
        self.pending = false;
    }

    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let compact = theme::compact_content(state.width);
        let (page_x, page_top, page_bottom) = theme::page_padding(compact);
        let nav_width =
            state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH);
        let content_width = (state.width
            - theme::visible_nav_width(state.width, nav_width)
            - 2.0 * page_x)
            .max(0.0);
        col()
            .w_full()
            .max_w(1240.0)
            .self_center()
            .h_full()
            .gap(SPACE_SECTION)
            .key("statistics-scroll")
            .scroll(ScrollSpec::default())
            .px(page_x)
            .pt(page_top)
            .pb(page_bottom)
            .child(header(colors))
            .child(self.activity(state, content_width))
            .child(self.forecast(state, content_width))
            .child(self.card_counts(colors))
    }
}

fn grouped(value: usize) -> String {
    let mut out = String::new();
    for chunk in value.to_string().as_bytes().rchunks(3) {
        if !out.is_empty() {
            out.insert(0, ',');
        }
        out.insert_str(0, from_utf8(chunk).unwrap_or(""));
    }
    out
}

fn duration_label(millis: u64) -> String {
    let seconds = millis.div_euclid(1_000);
    if seconds < 60 {
        return format!("{seconds}s");
    }
    if seconds < 3_600 {
        return format!(
            "{}m {}s",
            seconds.div_euclid(60),
            seconds.rem_euclid(60)
        );
    }
    format!(
        "{}h {}m",
        seconds.div_euclid(3_600),
        seconds.rem_euclid(3_600).div_euclid(60)
    )
}

fn label(value: impl Into<String>, size: f32, ink: rune::Color) -> El {
    text(value).font(theme::text_style(size, 400.0)).color(ink)
}

fn strong(value: impl Into<String>, size: f32, ink: rune::Color) -> El {
    text(value).font(theme::text_style(size, 700.0)).color(ink)
}

fn header(colors: Palette) -> El {
    col()
        .key("stats-page-title")
        .child(components::page_title("Statistics", colors.text))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a card owns its key, heading, subtitle, and header side"
)]
fn card(
    colors: Palette,
    key: &'static str,
    title: &str,
    subtitle: Option<String>,
    side: Option<El>,
) -> El {
    let mut heading = col().gap(6.0).child(
        text(title)
            .font(theme::text_style(18.0, 600.0))
            .color(colors.text),
    );
    if let Some(subtitle_text) = subtitle {
        heading = heading.child(label(subtitle_text, 14.0, colors.subtext));
    }
    let mut header = row()
        .w_full()
        .gap(16.0)
        .flex_wrap()
        .justify_between()
        .items_start()
        .mb(20.0)
        .child(heading);
    if let Some(side_element) = side {
        header = header.child(side_element);
    }
    col()
        .key(key)
        .w_full()
        .px(CARD_PADDING_X)
        .py(CARD_PADDING_Y)
        .radius(theme::PANEL_RADIUS)
        .fill(colors.base)
        .border(1.0, colors.surface0)
        .child(header)
}

fn dot_label(hue: rune::Color, name: &str, ink: rune::Color) -> El {
    row()
        .items_center()
        .gap(SPACE_GROUP)
        .child(el().w(8.0).h(8.0).radius(4.0).fill(hue))
        .child(label(name, 14.0, ink))
}
