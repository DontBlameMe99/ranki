//! Statistics screen: counters, heatmap, forecast, history, and card counts.

use chrono::DateTime;
#[cfg(test)]
use chrono::{Datelike, NaiveDate};
use ranki_model::{DeckStats, RevLog, RevLogKind, Store, Timing};
use ranki_storage::ReopeningCollection;
use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text};
use std::str::from_utf8;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    app::{State as AppState, UiAction, dispatch},
    components::{self, ButtonTone},
    theme::{self, Palette, SPACE_GROUP, SPACE_SECTION, Style, alpha},
};

const SECONDS_PER_DAY: i64 = 86_400;
const POLL_SECONDS: f64 = 0.05;
const DAYS: usize = 7;
const HEATMAP_WEEKS: usize = 24;
const HEATMAP_DAYS: usize = HEATMAP_WEEKS * DAYS;
const HEATMAP_CELL: f32 = 28.0;
const HEATMAP_GAP: f32 = 6.0;
const HEATMAP_GRID_WIDTH: f32 = 810.0;
const HEATMAP_LABEL_WIDTH: f32 = 25.56;
const CARD_PADDING_X: f32 = 29.0;
const CARD_PADDING_Y: f32 = 25.0;
const FORECAST_HEIGHT: f32 = 240.0;
const FORECAST_PEAK_HEIGHT: f32 = 170.0;
const FORECAST_MIN_BAR_HEIGHT: f32 = 6.0;
const FORECAST_BAR_WIDTH: f32 = 56.0;
const TILE_MIN_WIDTH: f32 = 180.0;
const FORECAST_DIVIDER_WIDTH: f32 = 1.0;
const FORECAST_DIVIDER_MARGIN: f32 = 8.0;
const KPI_MIN_WIDTH: f32 = 170.0;
const HEATMAP_SIDE_GAP: f32 = 48.0;
const HEATMAP_VIEWPORT_MAX: f32 =
    HEATMAP_LABEL_WIDTH + 10.0 + HEATMAP_GRID_WIDTH;
const ACTIVITY_HEADER_FIT: f32 = 440.0;
const FORECAST_HEADER_FIT: f32 = 532.0;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// One store read that fills the whole screen.
#[derive(Clone, Debug, Default)]
struct Snapshot {
    modified: i64,
    next_day_at: i64,
    stats: Statistics,
    forecast: Vec<usize>,
    totals: DeckStats,
    collection_start: i64,
}

type BuildResult = Result<Snapshot, String>;
type PendingResult = Arc<Mutex<Option<(u64, BuildResult)>>>;

/// One day of the review heatmap, oldest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayReviews {
    pub day: i64,
    pub reviews: usize,
    pub millis: u64,
    /// `Again`, `Hard`, `Good`, and `Easy` counts.
    pub ratings: [usize; 4],
}

impl DayReviews {
    /// Percentage of a day's answers that were not Again.
    #[must_use]
    pub fn accuracy_percent(&self) -> Option<u8> {
        percent(
            self.reviews,
            self.ratings.first().copied().unwrap_or_default(),
        )
    }
}

/// Review history aggregated for the statistics screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statistics {
    pub reviews_today: usize,
    pub millis_today: u64,
    /// `Again`, `Hard`, `Good`, and `Easy` counts for today.
    pub ratings_today: [usize; 4],
    /// Days ending today, oldest first.
    pub days: [DayReviews; HEATMAP_DAYS],
    pub streak: usize,
    pub total_reviews: usize,
    pub total_millis: u64,
}

impl Default for Statistics {
    fn default() -> Self {
        Self {
            reviews_today: 0,
            millis_today: 0,
            ratings_today: [0; 4],
            days: [DayReviews::default(); HEATMAP_DAYS],
            streak: 0,
            total_reviews: 0,
            total_millis: 0,
        }
    }
}

impl Statistics {
    /// Percentage of today's answers that were not Again.
    #[must_use]
    pub fn accuracy_percent(&self) -> Option<u8> {
        percent(
            self.reviews_today,
            self.ratings_today.first().copied().unwrap_or_default(),
        )
    }
}

/// One bar in the forecast chart: past reviews or upcoming dues.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ForecastDay {
    pub day: i64,
    pub reviews: usize,
    pub due: Option<usize>,
}

fn percent(total: usize, again: usize) -> Option<u8> {
    if total == 0 {
        return None;
    }
    let correct = total.saturating_sub(again);
    u8::try_from(correct.saturating_mul(100).div_euclid(total)).ok()
}

fn bump(ratings: &mut [usize; 4], rating: usize) {
    if let Some(cell) = ratings.get_mut(rating) {
        *cell = cell.saturating_add(1);
    }
}

/// Anki numbers days from the collection's creation time, not from midnight.
#[cfg(test)]
#[must_use]
pub const fn day_number(
    timestamp_secs: i64,
    collection_start_secs: i64,
) -> i64 {
    timestamp_secs
        .saturating_sub(collection_start_secs)
        .div_euclid(SECONDS_PER_DAY)
}

/// Index of a day in the Sunday-first week grid.
#[must_use]
pub fn weekday_index(day: i64, collection_start_secs: i64) -> usize {
    let absolute = collection_start_secs
        .div_euclid(SECONDS_PER_DAY)
        .saturating_add(day);
    usize::try_from(absolute.saturating_add(4).rem_euclid(7)).unwrap_or(0)
}

/// Sunday of the week containing the first heatmap day.
#[must_use]
pub fn heatmap_start(first_day: i64, collection_start_secs: i64) -> i64 {
    let offset = i64::try_from(weekday_index(first_day, collection_start_secs))
        .unwrap_or(0);
    first_day.saturating_sub(offset)
}

/// Weekday name for a heatmap day, using the Unix epoch as the anchor.
#[must_use]
pub fn weekday(day: i64, collection_start_secs: i64) -> &'static str {
    WEEKDAYS
        .get(weekday_index(day, collection_start_secs))
        .copied()
        .unwrap_or("Sun")
}

/// ISO calendar week for an Anki day.
#[cfg(test)]
#[must_use]
pub fn calendar_week(day: i64, collection_start_secs: i64) -> u32 {
    let epoch_day = collection_start_secs
        .div_euclid(SECONDS_PER_DAY)
        .saturating_add(day);
    NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|epoch| {
            epoch.checked_add_signed(chrono::Duration::days(epoch_day))
        })
        .map_or(1, |date| date.iso_week().week())
}

/// Joins seven days of reviews with seven days of scheduled dues.
#[must_use]
pub fn forecast_days(
    summary: &Statistics,
    due: &[usize],
) -> [ForecastDay; DAYS * 2] {
    let mut days = [ForecastDay::default(); DAYS * 2];
    let history = summary.days.iter().skip(HEATMAP_DAYS.saturating_sub(DAYS));
    for (slot, day) in days.iter_mut().zip(history) {
        *slot = ForecastDay {
            day: day.day,
            reviews: day.reviews,
            due: None,
        };
    }
    let today = summary.days.last().map_or(0, |day| day.day);
    for index in 0..DAYS {
        let Some(slot) = days.get_mut(DAYS.saturating_add(index)) else {
            continue;
        };
        *slot = ForecastDay {
            day: today.saturating_add(i64::try_from(index).unwrap_or(0)),
            reviews: 0,
            due: due.get(index).copied(),
        };
    }
    days
}

/// Aggregates a full review log using Anki's day boundaries.
#[must_use]
pub fn build_statistics_timed(
    history: &[RevLog],
    timing: &Timing,
) -> Statistics {
    let today = i64::from(timing.days_elapsed);
    build_statistics_impl(history, today, |timestamp| {
        today.saturating_sub(i64::from(timing.elapsed_days_since(timestamp)))
    })
}

/// Aggregates a full review log with fixed 86400-second days.
#[cfg(test)]
#[must_use]
pub fn build_statistics(
    history: &[RevLog],
    now_secs: i64,
    collection_start_secs: i64,
) -> Statistics {
    build_statistics_impl(
        history,
        day_number(now_secs, collection_start_secs),
        |timestamp| day_number(timestamp, collection_start_secs),
    )
}

fn build_statistics_impl(
    history: &[RevLog],
    today: i64,
    day_of: impl Fn(i64) -> i64,
) -> Statistics {
    let mut days = [DayReviews::default(); HEATMAP_DAYS];
    for (index, day) in days.iter_mut().enumerate() {
        let remaining = HEATMAP_DAYS.saturating_sub(1).saturating_sub(index);
        day.day = today.saturating_sub(i64::try_from(remaining).unwrap_or(0));
    }
    let mut summary = Statistics::default();
    for log in history {
        tally(&mut summary, &mut days, log, today, &day_of);
    }
    summary.days = days;
    summary.streak = ranki_model::review_streak(history, &day_of, today);
    summary
}

#[expect(
    clippy::too_many_arguments,
    reason = "one log needs its whole aggregation context"
)]
fn tally(
    summary: &mut Statistics,
    days: &mut [DayReviews; HEATMAP_DAYS],
    log: &RevLog,
    today: i64,
    day_of: &impl Fn(i64) -> i64,
) {
    if matches!(log.kind, RevLogKind::Manual | RevLogKind::Rescheduled) {
        return;
    }
    let day = day_of(log.id.div_euclid(1_000));
    let millis = u64::from(log.time_ms);
    summary.total_reviews = summary.total_reviews.saturating_add(1);
    summary.total_millis = summary.total_millis.saturating_add(millis);
    let rating = usize::from(log.ease.saturating_sub(1).min(3));
    let offset = today.saturating_sub(day);
    let window = i64::try_from(HEATMAP_DAYS).unwrap_or(168);
    if day <= today && offset < window {
        let back = usize::try_from(offset).unwrap_or(HEATMAP_DAYS);
        add_review(days, back, millis, rating);
    }
    if day == today {
        summary.reviews_today = summary.reviews_today.saturating_add(1);
        summary.millis_today = summary.millis_today.saturating_add(millis);
        bump(&mut summary.ratings_today, rating);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one day bucket needs its source values"
)]
fn add_review(
    days: &mut [DayReviews; HEATMAP_DAYS],
    back: usize,
    millis: u64,
    rating: usize,
) {
    let index = HEATMAP_DAYS.saturating_sub(1).saturating_sub(back);
    let Some(day) = days.get_mut(index) else {
        return;
    };
    day.reviews = day.reviews.saturating_add(1);
    day.millis = day.millis.saturating_add(millis);
    bump(&mut day.ratings, rating);
}

fn forecast_geometry(width: f32, compact: bool) -> (f32, f32, f32) {
    let gap = if compact { 4.0 } else { 10.0 };
    let bars =
        f32::from(u8::try_from(DAYS.saturating_mul(2)).unwrap_or(u8::MAX));
    let divider = FORECAST_DIVIDER_WIDTH + 2.0 * FORECAST_DIVIDER_MARGIN;
    let inner = width - 2.0 * CARD_PADDING_X;
    let column = (inner - gap * bars - divider) / bars;
    let bar = column.clamp(0.0, FORECAST_BAR_WIDTH);
    (bar, gap, column)
}

fn compact_forecast_value(value: usize) -> String {
    if value >= 1_000_000 {
        let millions = value.saturating_add(500_000).div_euclid(1_000_000);
        return format!("{}m", millions.min(99));
    }
    let thousands = value.saturating_add(500).div_euclid(1_000);
    if thousands >= 1_000 {
        return String::from("1m");
    }
    format!("{thousands}k")
}

fn forecast_value_label(count: Option<usize>, bar_width: f32) -> String {
    let value = count.unwrap_or_default();
    if bar_width < 32.0 && value >= 1_000 {
        return compact_forecast_value(value);
    }
    value.to_string()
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

fn activity_summary(total_days: usize, total: usize, peak: usize) -> String {
    format!(
        "{total_days} days, {} reviews, max {}/day",
        grouped(total),
        grouped(peak)
    )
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

const fn timestamp_of(
    day: i64,
    collection_start: i64,
) -> Option<DateTime<chrono::Utc>> {
    let secs =
        collection_start.saturating_add(day.saturating_mul(SECONDS_PER_DAY));
    DateTime::from_timestamp(secs, 0)
}

/// The month a week starts a new one in, or an empty label for the rest.
/// Narrow cells have no room for a label.
#[expect(
    clippy::too_many_arguments,
    reason = "a month label needs the week, its predecessor and the cell size"
)]
fn month_label(
    day: i64,
    previous: i64,
    cell: f32,
    collection_start: i64,
) -> String {
    if cell < 20.0 {
        return String::new();
    }
    let month = month_name(day, collection_start);
    if month == month_name(previous, collection_start) {
        String::new()
    } else {
        month
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a month cell needs its week, day, and cell size"
)]
fn month_cell(
    week: usize,
    week_start: i64,
    cell: f32,
    collection_start: i64,
) -> String {
    if week == 0 {
        return month_name(week_start, collection_start);
    }
    month_label(
        week_start,
        week_start.saturating_sub(7),
        cell,
        collection_start,
    )
}
fn month_name(day: i64, collection_start: i64) -> String {
    timestamp_of(day, collection_start)
        .map_or_else(String::new, |date| date.format("%b").to_string())
}

fn day_date(day: i64, collection_start: i64) -> String {
    timestamp_of(day, collection_start).map_or_else(
        || format!("Day {day}"),
        |date| date.format("%b %d, %Y").to_string(),
    )
}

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

    fn activity(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let peak = self
            .stats
            .days
            .iter()
            .map(|day| day.reviews)
            .max()
            .unwrap_or(0);
        let total = self
            .stats
            .days
            .iter()
            .fold(0_usize, |sum, day| sum.saturating_add(day.reviews));
        let panel = card(
            colors,
            "stats-card-activity",
            "Review activity",
            Some(activity_summary(HEATMAP_DAYS, total, peak)),
            Some(if width - 2.0 * CARD_PADDING_X < ACTIVITY_HEADER_FIT {
                activity_legend(colors)
            } else {
                activity_legend(colors).mt(4.0)
            }),
        );
        if let Some(error) = &self.error {
            return panel.child(error_state(state, error));
        }
        panel.child(
            row()
                .w_full()
                .gap(HEATMAP_SIDE_GAP)
                .flex_wrap()
                .items_start()
                .child(self.heatmap(colors, peak, width))
                .child(self.kpi(colors)),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the heatmap needs its own viewport width"
    )]
    fn heatmap(&self, colors: Palette, peak: usize, width: f32) -> El {
        let mut weekdays =
            col().gap(HEATMAP_GAP).w(HEATMAP_LABEL_WIDTH).mt(22.0);
        for name in WEEKDAYS {
            weekdays = weekdays.child(
                row().h(HEATMAP_CELL).items_center().child(label(
                    name,
                    12.0,
                    colors.subtext,
                )),
            );
        }
        let oldest = self.stats.days.first().map_or(0, |day| day.day);
        let today = self.stats.days.last().map_or(0, |day| day.day);
        let this_sunday = heatmap_start(today, self.collection_start);
        let start = this_sunday.saturating_sub(
            i64::try_from((HEATMAP_WEEKS - 1) * DAYS).unwrap_or(0),
        );
        let mut months = row()
            .w(HEATMAP_GRID_WIDTH)
            .h(16.0)
            .gap(HEATMAP_GAP)
            .mb(HEATMAP_GAP)
            .equal_columns(HEATMAP_WEEKS);
        for week in 0..HEATMAP_WEEKS {
            let week_start = start.saturating_add(
                i64::try_from(week.saturating_mul(DAYS)).unwrap_or(0),
            );
            let name = month_cell(
                week,
                week_start,
                HEATMAP_CELL,
                self.collection_start,
            );
            months =
                months.child(label(name, 12.0, colors.subtext).grid_cell(week));
        }
        let mut grid = row()
            .w(HEATMAP_GRID_WIDTH)
            .gap(HEATMAP_GAP)
            .equal_columns(HEATMAP_WEEKS)
            .key("statistics-heatmap-grid");
        for week in 0..HEATMAP_WEEKS {
            grid = grid.child(
                self.heatmap_column(colors, start, oldest, today, peak, week),
            );
        }
        let inner = width - 2.0 * CARD_PADDING_X;
        let beside = inner - HEATMAP_SIDE_GAP - KPI_MIN_WIDTH;
        let viewport = if beside >= 280.0 {
            beside.min(HEATMAP_VIEWPORT_MAX)
        } else {
            inner.min(HEATMAP_VIEWPORT_MAX)
        };
        let scroller = (viewport - HEATMAP_LABEL_WIDTH - HEATMAP_GAP).max(0.0);
        row()
            .w(viewport)
            .min_w(0.0)
            .items_start()
            .gap(HEATMAP_GAP)
            .pb(4.0)
            .child(weekdays)
            .child(
                col()
                    .key("stats-heatmap-scroll")
                    .w(scroller)
                    .min_w(0.0)
                    .scroll_x()
                    .child(
                        col().w(HEATMAP_GRID_WIDTH).child(months).child(grid),
                    ),
            )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one heatmap week needs its day window and level context"
    )]
    fn heatmap_column(
        &self,
        colors: Palette,
        start: i64,
        oldest: i64,
        today: i64,
        peak: usize,
        week: usize,
    ) -> El {
        let first = week.saturating_mul(DAYS);
        let mut column = col().gap(HEATMAP_GAP);
        for row_index in 0..DAYS {
            let index = first.saturating_add(row_index);
            let day = start.saturating_add(i64::try_from(index).unwrap_or(0));
            column = column.child(
                self.heatmap_cell(colors, index, day, oldest, today, peak),
            );
        }
        column
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one cell needs its day, window, and level context"
    )]
    fn heatmap_cell(
        &self,
        colors: Palette,
        index: usize,
        day: i64,
        oldest: i64,
        today: i64,
        peak: usize,
    ) -> El {
        let entry = self.heatmap_entry(day, oldest, today);
        let reviews = entry.map_or(0, |day| day.reviews);
        let level = if reviews == 0 || peak == 0 {
            0
        } else {
            u8::try_from(reviews.saturating_mul(4).div_euclid(peak))
                .unwrap_or(4)
                .clamp(1, 4)
        };
        let fill = match entry {
            None => colors.mantle,
            Some(_) if level == 0 => colors.surface0,
            Some(_) => level_fill(colors, level),
        };
        let mut heat = el()
            .key(format!("statistics-heatmap-{index}"))
            .size(HEATMAP_CELL, HEATMAP_CELL)
            .radius(7.0)
            .fill(fill)
            .label(format!(
                "{}, {} reviews",
                day_date(day, self.collection_start),
                reviews
            ));
        if self.hover == Some(day) {
            heat = heat.outline(2.0, -2.0, colors.text);
        } else if day == today {
            heat = heat.outline(2.0, -2.0, colors.peach);
        }
        with_hover(heat, day, entry.is_some())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a day is found inside the heatmap window"
    )]
    fn heatmap_entry(
        &self,
        day: i64,
        oldest: i64,
        today: i64,
    ) -> Option<&DayReviews> {
        if day < oldest || day > today {
            return None;
        }
        usize::try_from(today.saturating_sub(day))
            .ok()
            .filter(|&offset| offset < HEATMAP_DAYS)
            .and_then(|offset| {
                self.stats
                    .days
                    .get(HEATMAP_DAYS.saturating_sub(1).saturating_sub(offset))
            })
    }

    fn kpi(&self, colors: Palette) -> El {
        let hovered = self.hover.and_then(|day| {
            self.stats.days.iter().find(|entry| entry.day == day)
        });
        let accuracy = hovered
            .map_or_else(
                || self.stats.accuracy_percent(),
                DayReviews::accuracy_percent,
            )
            .map_or_else(|| String::from("–"), |value| format!("{value}%"));
        let millis = hovered.map_or(self.stats.millis_today, |day| day.millis);
        col()
            .gap(20.0)
            .min_w(KPI_MIN_WIDTH)
            .pt(22.0)
            .child(metric(
                "stats-kpi-streak",
                "Streak",
                format!("{} days", self.stats.streak),
                colors.peach,
                colors,
            ))
            .child(metric(
                "stats-kpi-accuracy",
                "Accuracy",
                accuracy,
                colors.green,
                colors,
            ))
            .child(metric(
                "stats-kpi-time",
                "Time spent learning",
                duration_label(millis),
                colors.text,
                colors,
            ))
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the chart needs one conditional divider between two groups"
    )]
    fn forecast(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let compact = theme::compact_content(state.width);
        let (bar_width, gap, _column) = forecast_geometry(width, compact);
        let days = forecast_days(&self.stats, &self.forecast);
        let peak = days
            .iter()
            .map(|day| day.due.unwrap_or(day.reviews))
            .max()
            .unwrap_or_default();
        let text_size = if compact { 11.0 } else { 13.0 };
        let subtitle = format!(
            "{} reviews · {} studied",
            grouped(self.stats.total_reviews),
            duration_label(self.stats.total_millis)
        );
        let legend = row()
            .gap(20.0)
            .flex_wrap()
            .child(dot_label(
                colors.mauve,
                "Reviews, last 7 days",
                colors.subtext,
            ))
            .child(dot_label(colors.green, "Due, next 7 days", colors.subtext));
        let mut bars = row()
            .w_full()
            .h(FORECAST_HEIGHT)
            .gap(gap)
            .items_end()
            .min_w(0.0)
            .key("stats-forecast-bars");
        for (index, day) in days.iter().enumerate() {
            if index == DAYS {
                bars = bars.child(forecast_divider(colors));
            }
            bars = bars.child(forecast_bar(
                colors,
                day,
                index,
                peak,
                bar_width,
                text_size,
                self.collection_start,
            ));
        }
        card(
            colors,
            "stats-card-forecast",
            "Forecast",
            Some(subtitle),
            Some(if width - 2.0 * CARD_PADDING_X < FORECAST_HEADER_FIT {
                legend.w_full().min_w(0.0)
            } else {
                legend.mt(4.5)
            }),
        )
        .child(bars)
    }

    fn card_counts(&self, colors: Palette) -> El {
        let totals = &self.totals;
        let counts = [
            ("New", totals.new_cards, colors.blue, "stats-tile-new"),
            (
                "Learning",
                totals.learning_cards,
                colors.red,
                "stats-tile-learning",
            ),
            (
                "Review",
                totals.review_cards,
                colors.green,
                "stats-tile-review",
            ),
            (
                "Total",
                totals.total_cards,
                colors.mauve,
                "stats-tile-total",
            ),
        ];
        let mut tiles =
            el().w_full().auto_fit_columns(TILE_MIN_WIDTH).gap(16.0);
        for (name, value, hue, key) in counts {
            tiles = tiles.child(
                col()
                    .key(key)
                    .px(20.0)
                    .py(16.0)
                    .radius(14.0)
                    .fill(colors.mantle)
                    .child(dot_label(hue, name, colors.subtext))
                    .child(
                        strong(value.to_string(), 28.0, colors.text).mt(6.0),
                    ),
            );
        }
        card(colors, "stats-card-cards", "Cards", None, None).child(tiles)
    }
}

fn with_hover(cell: El, day: i64, enabled: bool) -> El {
    if !enabled {
        return cell;
    }
    cell.on_hover_change(move |state, inside, _tx| {
        set_hover(state, day, inside);
    })
}

fn set_hover(state: &mut AppState, day: i64, inside: bool) {
    if inside {
        state.statistics.hover = Some(day);
    } else if state.statistics.hover == Some(day) {
        state.statistics.hover = None;
    }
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

fn activity_legend(colors: Palette) -> El {
    let mut cells = row().items_center().gap(6.0).child(label(
        "Less",
        13.0,
        colors.subtext,
    ));
    for (index, fill) in [
        colors.surface0,
        alpha(colors.mauve, 0.3),
        alpha(colors.mauve, 0.5),
        alpha(colors.mauve, 0.75),
        colors.mauve,
    ]
    .into_iter()
    .enumerate()
    {
        cells = cells.child(
            el().key(format!("stats-legend-swatch-{index}"))
                .size(14.0, 14.0)
                .radius(4.0)
                .fill(fill),
        );
    }
    cells.child(label("More", 13.0, colors.subtext))
}
fn error_state(state: &AppState, error: &str) -> El {
    let colors = state.colors();
    col()
        .w_full()
        .min_h(150.0)
        .items_center()
        .justify_center()
        .gap(SPACE_GROUP)
        .child(
            text("Could not load review history")
                .font(theme::text_style(14.0, 600.0))
                .color(colors.red),
        )
        .child(
            text(error)
                .max_lines(3)
                .font(theme::text_style(12.0, 400.0))
                .color(colors.subtext),
        )
        .child(
            components::button(
                Style::new(colors, state.theme()),
                ButtonTone::Primary,
                "Retry",
            )
            .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
                dispatch(app, UiAction::RetryStatistics, tx);
            }),
        )
}

fn dot_label(hue: rune::Color, name: &str, ink: rune::Color) -> El {
    row()
        .items_center()
        .gap(SPACE_GROUP)
        .child(el().w(8.0).h(8.0).radius(4.0).fill(hue))
        .child(label(name, 14.0, ink))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a metric needs its key, label, value, and ink"
)]
fn metric(
    key: &'static str,
    name: &str,
    value: String,
    hue: rune::Color,
    colors: Palette,
) -> El {
    col()
        .key(key)
        .child(label(name, 14.0, colors.subtext))
        .child(strong(value, 28.0, hue).mt(2.0))
}

fn level_fill(colors: Palette, level: u8) -> rune::Color {
    match level {
        1 => alpha(colors.mauve, 0.3),
        2 => alpha(colors.mauve, 0.5),
        3 => alpha(colors.mauve, 0.75),
        _ => colors.mauve,
    }
}

fn bar_height(value: usize, peak: usize) -> f32 {
    if peak == 0 || value == 0 {
        return FORECAST_MIN_BAR_HEIGHT;
    }
    let count = u16::try_from(value).unwrap_or(u16::MAX);
    let top = u16::try_from(peak).unwrap_or(u16::MAX);
    (FORECAST_PEAK_HEIGHT * f32::from(count) / f32::from(top))
        .round()
        .max(FORECAST_MIN_BAR_HEIGHT)
}

const fn bar_hue(value: usize, future: bool, colors: Palette) -> rune::Color {
    if value == 0 {
        colors.surface0
    } else if future {
        colors.green
    } else {
        colors.mauve
    }
}

const fn day_ink(index: usize, colors: Palette) -> rune::Color {
    if index == DAYS.saturating_sub(1) {
        colors.mauve
    } else if index == DAYS {
        colors.green
    } else {
        colors.subtext
    }
}

fn forecast_divider(colors: Palette) -> El {
    el().key("stats-forecast-divider")
        .w(FORECAST_DIVIDER_WIDTH)
        .h(FORECAST_HEIGHT)
        .mx(FORECAST_DIVIDER_MARGIN)
        .fill(colors.surface0)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one forecast bar needs its day, index, peak, and geometry"
)]
fn forecast_bar(
    colors: Palette,
    day: &ForecastDay,
    index: usize,
    peak: usize,
    bar_width: f32,
    text_size: f32,
    collection_start: i64,
) -> El {
    let future = index >= DAYS;
    let count = if future { day.due } else { Some(day.reviews) };
    let value = count.unwrap_or_default();
    let name = weekday(day.day, collection_start);
    let mut bar = col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_end()
        .gap(6.0)
        .child(
            text(forecast_value_label(count, bar_width))
                .font(theme::text_style(text_size, 500.0))
                .color(colors.text),
        )
        .child(
            el().key(format!("stats-forecast-bar-{index}"))
                .w_full()
                .max_w(FORECAST_BAR_WIDTH)
                .h(bar_height(value, peak))
                .radius(8.0)
                .fill(bar_hue(value, future, colors)),
        );
    if text_size >= 12.0 {
        bar = bar.child(label(name, text_size, day_ink(index, colors)));
    }
    bar
}

fn wall_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(i64::MAX)
}

fn timing_for(state: &AppState, now: i64) -> Timing {
    state.store.timing(now).unwrap_or_else(|_| {
        let created = state
            .store
            .collection_created()
            .unwrap_or(state.statistics.collection_start);
        Timing::v1(now, created)
    })
}

const fn cache_fresh(state: &AppState, timing: &Timing) -> bool {
    let cache = &state.statistics;
    cache.error.is_none()
        && !cache.pending
        && cache.built_at == state.collection_modified
        && cache.next_day_at == timing.next_day_at
}

fn read_snapshot(store: &dyn Store, timing: &Timing, now: i64) -> BuildResult {
    let modified = store.collection_modified().map_err(|e| e.to_string())?;
    let history = store.review_history().map_err(|e| e.to_string())?;
    let stats = build_statistics_timed(&history, timing);
    Ok(Snapshot {
        modified,
        next_day_at: timing.next_day_at,
        stats,
        forecast: store.due_forecast(DAYS, now).unwrap_or_default(),
        totals: store.stats(None, now).unwrap_or_default(),
        collection_start: store.collection_created().unwrap_or(0),
    })
}

fn publish(slot: &PendingResult, generation: u64, result: BuildResult) {
    let Ok(mut guard) = slot.lock() else {
        return;
    };
    if guard
        .as_ref()
        .is_none_or(|(current, _)| *current <= generation)
    {
        *guard = Some((generation, result));
    }
}

fn commit(state: &mut AppState, snapshot: Snapshot) {
    let cache = &mut state.statistics;
    cache.stats = snapshot.stats;
    cache.forecast = snapshot.forecast;
    cache.totals = snapshot.totals;
    cache.collection_start = snapshot.collection_start;
    cache.built_at = snapshot.modified;
    cache.next_day_at = snapshot.next_day_at;
    cache.error = None;
    cache.hover = None;
}

/// Starts a background read of the review log when the cache is stale.
///
/// The small counters are filled inline so the first frame has data. The
/// review log, which can be large, is read on a separate connection.
pub fn refresh(state: &mut AppState, tx: &mut Tx) {
    poll(state);
    let now = wall_secs();
    let timing = timing_for(state, now);
    if cache_fresh(state, &timing) {
        return;
    }
    let generation = state.statistics.generation.wrapping_add(1);
    state.statistics.generation = generation;
    state.statistics.pending = true;
    state.statistics.collection_start = state
        .store
        .collection_created()
        .unwrap_or(state.statistics.collection_start);
    state.statistics.forecast =
        state.store.due_forecast(DAYS, now).unwrap_or_default();
    state.statistics.totals = state.store.stats(None, now).unwrap_or_default();

    let slot = Arc::clone(&state.statistics.result);
    let collection = state.options.paths.collection.clone();
    let spawned = thread::Builder::new()
        .name(String::from("ranki-statistics"))
        .spawn(move || {
            let store = ReopeningCollection::new(&collection);
            let result = read_snapshot(&store, &timing, now);
            publish(&slot, generation, result);
        });
    if spawned.is_err() {
        refresh_now(state);
    }
    poll_with_tx(state, tx);
}

/// Reads the statistics inline, for headless scenes and tests at t=0.
pub fn refresh_now(state: &mut AppState) {
    let now = wall_secs();
    let timing = timing_for(state, now);
    state.statistics.generation = state.statistics.generation.wrapping_add(1);
    state.statistics.pending = false;
    if let Ok(mut guard) = state.statistics.result.lock() {
        *guard = None;
    }
    match read_snapshot(state.store.as_ref(), &timing, now) {
        Ok(snapshot) => commit(state, snapshot),
        Err(error) => state.statistics.error = Some(error),
    }
}

/// Commits a finished background read, if it is still current.
pub fn poll(state: &mut AppState) -> bool {
    let received = state
        .statistics
        .result
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some((generation, result)) = received else {
        return false;
    };
    if generation != state.statistics.generation {
        return false;
    }
    state.statistics.pending = false;
    match result {
        Ok(snapshot) => commit(state, snapshot),
        Err(error) => state.statistics.error = Some(error),
    }
    true
}

/// Same as [`poll`], re-arming the wake while a read is still in flight.
pub fn poll_with_tx(state: &mut AppState, tx: &mut Tx) -> bool {
    let changed = poll(state);
    if state.statistics.pending {
        tx.wake_at(state.clock + POLL_SECONDS);
    }
    changed
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "module handle takes the app action by value"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    if action == UiAction::RetryStatistics {
        state.statistics.error = None;
        refresh(state, tx);
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::{Rating, RevLog, RevLogKind};
    use rune::{Cx, El, Env, Runtime, col};

    use crate::theme;

    use super::{
        DAYS, ForecastDay, HEATMAP_DAYS, State as StatsState, Statistics,
        build_statistics, calendar_week, compact_forecast_value, forecast_days,
        heatmap_start, wall_secs, weekday, weekday_index,
    };

    const START: i64 = 1_700_000_000;

    #[expect(
        clippy::arithmetic_side_effects,
        reason = "test timestamps are small constants"
    )]
    fn log(day: i64, rating: Rating, millis: u32) -> RevLog {
        RevLog {
            id: (START + day * 86_400) * 1_000,
            card_id: 1,
            usn: 0,
            ease: rating.code(),
            interval: 1,
            last_interval: 0,
            factor: 2_500,
            time_ms: millis,
            kind: RevLogKind::Review,
        }
    }

    #[test]
    fn aggregation_counts_today_ratings_and_streak() {
        let logs = [
            log(3, Rating::Good, 1_000),
            log(3, Rating::Again, 500),
            log(3, Rating::Easy, 1_500),
            log(2, Rating::Good, 2_000),
        ];
        let summary = build_statistics(&logs, START + 3 * 86_400 + 100, START);
        assert_eq!(summary.reviews_today, 3);
        assert_eq!(summary.ratings_today, [1, 0, 1, 1]);
        assert_eq!(summary.accuracy_percent(), Some(66));
        assert_eq!(summary.total_reviews, 4);
        assert_eq!(summary.streak, 2);
        assert_eq!(summary.days.last().unwrap().reviews, 3);
    }

    #[test]
    fn manual_logs_are_not_reviews() {
        let mut entry = log(0, Rating::Good, 100);
        entry.kind = RevLogKind::Manual;
        let summary = build_statistics(&[entry], START, START);
        assert_eq!(summary.total_reviews, 0);
        assert_eq!(summary.reviews_today, 0);
    }

    #[test]
    fn heatmap_starts_on_sunday() {
        let oldest = 6 - i64::try_from(HEATMAP_DAYS - 1).unwrap();
        let start = heatmap_start(oldest, START);
        assert_eq!(weekday_index(start, START), 0);
        assert_eq!(weekday(0, START), "Tue");
        assert!(start <= oldest);
    }

    #[test]
    fn forecast_joins_history_and_due() {
        let summary = build_statistics(&[], START + 6 * 86_400, START);
        let days = forecast_days(&summary, &[2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(days.len(), DAYS * 2);
        assert_eq!(
            days.get(DAYS).copied(),
            Some(ForecastDay {
                day: 6,
                reviews: 0,
                due: Some(2),
            })
        );
        assert_eq!(
            days.last().copied(),
            Some(ForecastDay {
                day: 12,
                reviews: 0,
                due: Some(8),
            })
        );
    }

    #[test]
    fn labels_and_weeks_stay_short() {
        assert_eq!(compact_forecast_value(5_555), "6k");
        assert_eq!(compact_forecast_value(999_499), "999k");
        assert_eq!(compact_forecast_value(999_999), "1m");
        assert_eq!(Statistics::default().accuracy_percent(), None);
        assert_eq!(calendar_week(0, START), 46);
    }

    #[test]
    fn wall_clock_is_unix_seconds() {
        assert!(wall_secs() > START);
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn heatmap_view(_: &(), _cx: &mut Cx<()>) -> El {
        col()
            .w(320.0)
            .padding(16.0)
            .child(StatsState::default().heatmap(theme::mocha(), 0, 288.0))
    }

    fn by_text(rt: &Runtime<()>, value: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some(value))
            .expect("text element")
    }

    #[test]
    fn weekday_labels_stay_fixed_when_the_grid_scrolls() {
        let mut rt =
            Runtime::new((), heatmap_view, (320.0, 568.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let sunday = by_text(&rt, "Sun").rect[0];
        let grid = rt
            .elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref() == Some("statistics-heatmap-grid")
            })
            .expect("grid")
            .rect[0];
        let scroller = rt
            .elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref() == Some("stats-heatmap-scroll")
            })
            .expect("scroller")
            .rect[0];
        assert!(sunday < scroller);

        rt.update(|(), tx| {
            tx.scroll_to_instant("stats-heatmap-scroll", 300.0, 0.0);
        });
        rt.frame(0.0);
        let scrolled_grid = rt
            .elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref() == Some("statistics-heatmap-grid")
            })
            .expect("scrolled grid")
            .rect[0];
        assert!(scrolled_grid < grid);
        assert_eq!(by_text(&rt, "Sun").rect[0], sunday);
    }
}
