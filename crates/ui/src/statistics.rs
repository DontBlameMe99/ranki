//! Statistics screen: activity, trends, retention, answers, intervals, time,
//! forecast, and card counts.

mod aggregate;
mod answers;
mod chart;
mod forecast;
mod heatmap;
mod intervals;
mod refresh;
mod retention;
mod scene;
mod summary;
mod time;
mod trends;

use std::str::from_utf8;

use ranki_model::DeckStats;
use rune::{Anim, Color, Cursor, Cx, El, ScrollSpec, col, el, row, text};

use crate::{
    app::{State as AppState, UiAction, dispatch},
    components,
    theme::{self, Bordered, Palette, Rounding},
};

use self::refresh::PendingResult;
use crate::theme::Pad;
use crate::theme::Space;

pub use self::aggregate::{Range, Statistics, trend};
#[cfg(test)]
pub use self::aggregate::{Slice, StateAnswers, Tally};
pub use self::refresh::{handle, poll_with_tx, refresh};
pub use self::scene::seed_scene;

/// Side padding inside a statistics card.
const CARD_PADDING_X: Space = Space::units(7);
/// Top and bottom padding inside a statistics card.
const CARD_PADDING_Y: Space = Space::SECTION;

/// Cached statistics for the screen.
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
    /// Window the trend charts cover.
    pub range: Range,
    /// Generation of the newest refresh, used to drop late background reads.
    pub generation: u64,
    /// Whether a background snapshot is still in flight.
    pub pending: bool,
    /// Scroller width the heatmap was last aligned to the current week at.
    /// 0 means it still owes an alignment for the next measured width.
    pub heatmap_aligned_width: f32,
    result: PendingResult,
}

impl Default for State {
    fn default() -> Self {
        Self {
            built_at: 0,
            next_day_at: 0,
            collection_start: 0,
            stats: Statistics::default(),
            forecast: Vec::new(),
            totals: DeckStats::default(),
            error: None,
            hover: None,
            range: Range::Month,
            generation: 0,
            pending: false,
            heatmap_aligned_width: 0.0,
            result: PendingResult::default(),
        }
    }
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
        let window = trend(&self.stats.days, self.range, self.collection_start);
        let slice = self.stats.slice(self.range);
        let compact = theme::compact_content(state.width);
        let (page_x, page_top, page_bottom) = theme::page_padding(compact);
        let nav_width =
            state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH);
        let content_width = (state.width
            - theme::visible_nav_width(state.width, nav_width)
            - page_x.times(2).px())
        .max(0.0);
        col()
            .w_full()
            .h_full()
            .min_h(0.0)
            .key("statistics-scroll")
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .w_full()
                    .max_w(1240.0)
                    .self_center()
                    .gap_by(Space::SECTION)
                    .pad_x(page_x)
                    .pad_t(page_top)
                    .pad_b(page_bottom)
                    .child(header(state, self.range))
                    .child(self.activity(state, content_width))
                    .child(self.trends(state, &window))
                    .child(self.retention(state, slice))
                    .child(Self::answers(state, &window, slice))
                    .child(Self::intervals(state, slice, content_width))
                    .child(Self::time_of_day(state, &window, slice))
                    .child(self.forecast(state))
                    .child(self.card_counts(colors)),
            )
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

fn days_copy(days: usize) -> String {
    if days == 1 {
        String::from("1 day")
    } else {
        format!("{days} days")
    }
}

fn duration_label(millis: u64) -> String {
    let seconds = millis.div_euclid(1_000);
    let hours = seconds.div_euclid(3_600);
    let minutes = seconds.rem_euclid(3_600).div_euclid(60);
    if hours > 0 {
        if minutes == 0 {
            return format!("{hours}h");
        }
        return format!("{hours}h {minutes}m");
    }
    if minutes == 0 && millis > 0 {
        return String::from("<1m");
    }
    format!("{minutes}m")
}

fn label(value: impl Into<String>, size: f32, ink: rune::Color) -> El {
    text(value).font(theme::text_style(size, 400.0)).color(ink)
}

fn strong(value: impl Into<String>, size: f32, ink: rune::Color) -> El {
    text(value).font(theme::text_style(size, 700.0)).color(ink)
}

fn header(state: &AppState, range: Range) -> El {
    let colors = state.colors();
    row()
        .key("stats-page-title")
        .w_full()
        .gap_by(Space::BLOCK)
        .flex_wrap()
        .justify_between()
        .items_center()
        .child(components::page_title("Statistics", colors.text))
        .child(range_picker(colors, range))
}

/// The window every time-scoped card reads.
fn range_picker(colors: Palette, selected: Range) -> El {
    let mut pills = row()
        .gap_by(Space::INLINE)
        .pad(Space::INLINE)
        .rounded(Rounding::Control)
        .fill(colors.mantle)
        .rim(colors.surface0)
        .border_layout();
    for range in Range::ALL {
        let picked = selected == range;
        pills = pills.child(
            row()
                .key(format!("stats-range-{}", range.slug()))
                .role("button")
                .checked(picked)
                .focusable(true)
                .label(range.label())
                .help(range_help(range))
                .h(30.0)
                .pad_x(Space::BLOCK)
                .rounded(Rounding::Chip)
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover_group_pointer()
                .hover_motion(Anim::INSTANT, Anim::INSTANT)
                .fill(if picked {
                    colors.mauve
                } else {
                    Color::TRANSPARENT
                })
                .focus_ring(2.0, 2.0, colors.mauve)
                .on_press_tx(move |app: &mut AppState, tx: &mut rune::Tx| {
                    dispatch(app, UiAction::SetStatsRange(range), tx);
                })
                .child(
                    text(range.label())
                        .font(theme::text_style(
                            13.0,
                            if picked { 600.0 } else { 500.0 },
                        ))
                        .color(if picked {
                            colors.crust
                        } else {
                            colors.subtext
                        }),
                ),
        );
    }
    el().key("stats-range")
        .role("group")
        .label("Range")
        .focus_group()
        .child(pills)
}

/// What each window covers.
const fn range_help(range: Range) -> &'static str {
    match range {
        Range::Month => "The last month of study.",
        Range::Quarter => "The last three months of study.",
        Range::All => "Everything in the collection's history.",
    }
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
    let mut heading = col().gap_by(Space::GROUP).child(
        text(title)
            .font(theme::text_style(18.0, 600.0))
            .color(colors.text),
    );
    if let Some(subtitle_text) = subtitle {
        heading =
            heading.child(label(subtitle_text, 14.0, colors.subtext).wrap());
    }
    let mut header = row()
        .w_full()
        .gap_by(Space::BLOCK)
        .flex_wrap()
        .justify_between()
        .items_start()
        .margin_b(Space::units(5))
        .child(heading);
    if let Some(side_element) = side {
        header = header.child(side_element);
    }
    col()
        .key(key)
        .w_full()
        .pad_x(CARD_PADDING_X)
        .pad_y(CARD_PADDING_Y)
        .rounded(Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .child(header)
}

fn dot_label(hue: rune::Color, name: &str, ink: rune::Color) -> El {
    row()
        .items_center()
        .gap_by(Space::GROUP)
        .child(el().w(8.0).h(8.0).rounded(Rounding::Pill).fill(hue))
        .child(label(name, 14.0, ink))
}

#[cfg(test)]
mod tests {
    use super::days_copy;

    #[test]
    fn one_day_reads_as_a_day() {
        assert_eq!(days_copy(1), "1 day");
        assert_eq!(days_copy(0), "0 days");
        assert_eq!(days_copy(30), "30 days");
    }
}
