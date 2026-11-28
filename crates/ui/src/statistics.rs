//! Statistics screen: counters, heatmap, forecast, history, and card counts.

use chrono::DateTime;
#[cfg(test)]
use chrono::{Datelike, NaiveDate};
use ranki_model::{DeckStats, RevLog, RevLogKind, Store, Timing};
use ranki_storage::ReopeningCollection;
use rune::tok::TextStyle;
use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    app::{State as AppState, UiAction, dispatch},
    components::{self, ButtonTone},
    theme::{
        self, Palette, SPACE_BLOCK, SPACE_GROUP, SPACE_INLINE, SPACE_SECTION,
        Style, alpha, blend, queue_text, rating_fill, rating_label,
    },
};

const SECONDS_PER_DAY: i64 = 86_400;
const POLL_SECONDS: f64 = 0.05;
const DAYS: usize = 7;
const HEATMAP_WEEKS: usize = 24;
const HEATMAP_DAYS: usize = HEATMAP_WEEKS * 7;
const HEATMAP_COLUMNS: usize = HEATMAP_WEEKS + 1;
const HEATMAP_CELL: f32 = 26.0;
const HEATMAP_LABEL_WIDTH: f32 = 32.0;
const PANEL_PADDING: f32 = 48.0;
const FORECAST_BAR_WIDTH: f32 = 48.0;
const HISTORY_DAYS: usize = 14;
const EMPTY_CHART_COPY: &str = "Review a card to see your activity";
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

fn heatmap_geometry(width: f32) -> (f32, f32) {
    let gap = if width < 700.0 { 2.0 } else { 4.0 };
    let inner = width - PANEL_PADDING - HEATMAP_LABEL_WIDTH - SPACE_GROUP;
    let columns = f32::from(u8::try_from(HEATMAP_COLUMNS).unwrap_or(u8::MAX));
    let cell = (inner - gap * (columns - 1.0)) / columns;
    (cell.clamp(6.0, HEATMAP_CELL), gap)
}

fn forecast_geometry(width: f32) -> (f32, f32) {
    let gap = if width < 760.0 {
        SPACE_GROUP
    } else {
        SPACE_BLOCK
    };
    let bars =
        f32::from(u8::try_from(DAYS.saturating_mul(2)).unwrap_or(u8::MAX));
    let inner = width - PANEL_PADDING;
    let bar = (inner - gap * (bars - 1.0)) / bars;
    (bar.clamp(10.0, FORECAST_BAR_WIDTH), gap)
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
    match count {
        None => String::from("-"),
        Some(value) if bar_width < 32.0 && value > 0 => {
            if value < 1_000 {
                value.to_string()
            } else {
                compact_forecast_value(value)
            }
        }
        Some(_) if bar_width < 32.0 => String::new(),
        Some(value) => value.to_string(),
    }
}

fn charts_are_empty(summary: &Statistics, due: &[usize]) -> bool {
    summary.total_reviews == 0 && due.iter().all(|&count| count == 0)
}

fn activity_summary(total_days: usize, total: usize, peak: usize) -> String {
    format!("{total_days} days, {total} reviews, max {peak}/day")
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

fn short_date(day: i64, collection_start: i64) -> String {
    timestamp_of(day, collection_start).map_or_else(
        || format!("Day {day}"),
        |date| date.format("%a %d").to_string(),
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
        let theme = state.theme();
        let mobile = theme::is_mobile_width(state.width);
        let page_width = theme::page_width(
            state.width,
            state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH),
        );
        let left_width = (page_width - SPACE_SECTION) * 0.62;
        let right_width = page_width - left_width - SPACE_SECTION;
        let width = if mobile { page_width } else { left_width };
        let mut page = col()
            .w_full()
            .h_full()
            .gap(SPACE_SECTION)
            .key("statistics-scroll")
            .scroll(ScrollSpec::default())
            .px(theme::PAGE_X)
            .py(theme::PAGE_Y)
            .child(header(colors));
        if mobile {
            return page
                .child(self.activity(state, width))
                .child(self.forecast(state, page_width))
                .child(self.history(colors, theme))
                .child(self.card_counts(colors, theme));
        }
        page = page
            .child(
                row()
                    .w_full()
                    .gap(SPACE_SECTION)
                    .items_start()
                    .child(
                        col()
                            .grow(1.62)
                            .min_w(0.0)
                            .child(self.activity(state, width)),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(self.forecast(state, right_width)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(SPACE_SECTION)
                    .items_start()
                    .child(
                        col()
                            .grow(1.62)
                            .min_w(0.0)
                            .child(self.history(colors, theme)),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(self.card_counts(colors, theme)),
                    ),
            );
        page
    }

    fn activity(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let mut panel = titled(colors, "Review activity");
        if let Some(error) = &self.error {
            return panel.child(error_state(state, error));
        }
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
        panel = panel.child(
            row()
                .w_full()
                .gap(SPACE_BLOCK)
                .flex_wrap()
                .items_center()
                .justify_between()
                .child(label(
                    activity_summary(HEATMAP_DAYS, total, peak),
                    12.0,
                    colors.subtext,
                ))
                .child(legend(colors)),
        );
        panel = panel.child(if charts_are_empty(&self.stats, &self.forecast) {
            empty_chart(colors)
        } else {
            self.heatmap(colors, width, peak)
        });
        panel
            .child(components::divider(colors.surface1))
            .child(self.hover_details(colors, state.theme()))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the heatmap needs its geometry"
    )]
    fn heatmap(&self, colors: Palette, width: f32, peak: usize) -> El {
        let (cell, gap) = heatmap_geometry(width);
        let mut labels = col()
            .gap(gap)
            .w(HEATMAP_LABEL_WIDTH)
            .child(el().h(cell.min(14.0)));
        for name in WEEKDAYS {
            labels = labels.child(row().h(cell).items_center().child(label(
                name,
                cell.min(11.0),
                colors.subtext,
            )));
        }
        let oldest = self.stats.days.first().map_or(0, |day| day.day);
        let today = self.stats.days.last().map_or(0, |day| day.day);
        let start = heatmap_start(oldest, self.collection_start);
        let mut columns = row()
            .gap(gap)
            .min_w(0.0)
            .grow(1.0)
            .key("statistics-heatmap-grid")
            .scroll_x();
        for week in 0..HEATMAP_COLUMNS {
            columns = columns.child(self.heatmap_column(
                colors, start, oldest, today, peak, cell, gap, week,
            ));
        }
        row()
            .w_full()
            .gap(SPACE_GROUP)
            .items_center()
            .justify_center()
            .child(labels)
            .child(columns)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one heatmap week needs its geometry"
    )]
    fn heatmap_column(
        &self,
        colors: Palette,
        start: i64,
        oldest: i64,
        today: i64,
        peak: usize,
        cell: f32,
        gap: f32,
        week: usize,
    ) -> El {
        let first = week.saturating_mul(7);
        let week_start =
            start.saturating_add(i64::try_from(first).unwrap_or(0));
        let name = week_label(
            week_start,
            week_start.saturating_sub(7),
            cell,
            self.collection_start,
        );
        let mut column = col().gap(gap).child(
            row()
                .w(cell)
                .h(cell.min(14.0))
                .items_center()
                .justify_center()
                .child(label(name, cell.min(11.0), colors.subtext)),
        );
        for row_index in 0..7 {
            let index = first.saturating_add(row_index);
            let day = start.saturating_add(i64::try_from(index).unwrap_or(0));
            column =
                column.child(self.heatmap_cell(
                    colors, index, day, oldest, today, peak, cell,
                ));
        }
        column
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one cell needs its day and geometry"
    )]
    fn heatmap_cell(
        &self,
        colors: Palette,
        index: usize,
        day: i64,
        oldest: i64,
        today: i64,
        peak: usize,
        cell: f32,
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
        let fill = if entry.is_none() {
            alpha(colors.surface1, 0.2)
        } else {
            level_fill(colors, level)
        };
        let border = if self.hover == Some(day) {
            colors.text
        } else if day == today {
            colors.peach
        } else {
            alpha(colors.text, 0.0)
        };
        let heat = el()
            .key(format!("statistics-heatmap-{index}"))
            .w(cell)
            .h(cell)
            .radius(6.0)
            .border(1.0, border)
            .fill(fill)
            .label(format!(
                "{}, {} reviews",
                day_date(day, self.collection_start),
                reviews
            ));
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

    fn hover_details(&self, colors: Palette, theme: theme::Theme) -> El {
        let hovered = self.hover.and_then(|day| {
            self.stats.days.iter().find(|entry| entry.day == day)
        });
        let caption = hovered.map(|day| {
            format!(
                "{}, {} reviews",
                day_date(day.day, self.collection_start),
                day.reviews
            )
        });
        let accuracy = hovered
            .map_or_else(
                || self.stats.accuracy_percent(),
                DayReviews::accuracy_percent,
            )
            .map_or_else(|| String::from("-"), |value| format!("{value}%"));
        let millis = hovered.map_or(self.stats.millis_today, |day| day.millis);
        let mut details = col().w_full().gap(SPACE_BLOCK);
        if let Some(caption_text) = caption {
            details = details.child(strong(caption_text, 12.0, colors.text));
        }
        details.child(
            row()
                .w_full()
                .gap(SPACE_BLOCK)
                .flex_wrap()
                .child(metric(
                    colors,
                    "Accuracy",
                    accuracy,
                    queue_text(2, theme),
                ))
                .child(metric(
                    colors,
                    "Time spent learning",
                    duration_label(millis),
                    colors.text,
                ))
                .child(metric(
                    colors,
                    "Streak",
                    format!("{} days", self.stats.streak),
                    colors.peach,
                )),
        )
    }

    fn forecast(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let theme = state.theme();
        let (bar_width, gap) = forecast_geometry(width);
        let days = forecast_days(&self.stats, &self.forecast);
        let peak = days
            .iter()
            .map(|day| day.due.unwrap_or(day.reviews))
            .max()
            .unwrap_or_default();
        let due_text = queue_text(2, theme);
        let mut panel = titled(colors, "Forecast");
        panel = panel.child(label(
            format!(
                "{} reviews  {} studied",
                self.stats.total_reviews,
                duration_label(self.stats.total_millis)
            ),
            12.0,
            colors.subtext,
        ));
        panel = panel.child(
            row()
                .w_full()
                .gap(SPACE_BLOCK)
                .flex_wrap()
                .child(dot_label(
                    colors.mauve,
                    "Reviews, last 7 days",
                    colors.subtext,
                ))
                .child(dot_label(colors.green, "Due, next 7 days", due_text)),
        );
        if charts_are_empty(&self.stats, &self.forecast) {
            return panel.child(empty_chart(colors));
        }
        let text_size = if bar_width < 20.0 { 9.0 } else { 12.0 };
        let mut bars = row().w_full().h(150.0).gap(gap).items_end().min_w(0.0);
        for (index, day) in days.iter().enumerate() {
            bars = bars.child(forecast_bar(
                colors,
                day,
                index,
                peak,
                bar_width,
                text_size,
                due_text,
                self.collection_start,
            ));
        }
        panel.child(bars)
    }

    fn history(&self, colors: Palette, theme: theme::Theme) -> El {
        let mut panel = titled(colors, "Review history");
        let first = self.stats.days.len().saturating_sub(HISTORY_DAYS);
        let peak = self
            .stats
            .days
            .iter()
            .skip(first)
            .map(|day| day.reviews)
            .max()
            .unwrap_or_default();
        panel = panel.child(label(
            format!("Last {HISTORY_DAYS} days, max {peak}/day"),
            12.0,
            colors.subtext,
        ));
        panel = panel.child(
            row()
                .w_full()
                .gap(SPACE_GROUP)
                .flex_wrap()
                .child(dot_label(colors.mauve, "Reviews", colors.subtext))
                .child(dot_label(
                    rating_fill(1, theme),
                    "Again",
                    rating_label(1, theme),
                ))
                .child(dot_label(
                    rating_fill(2, theme),
                    "Hard",
                    rating_label(2, theme),
                ))
                .child(dot_label(
                    rating_fill(3, theme),
                    "Good",
                    rating_label(3, theme),
                ))
                .child(dot_label(
                    rating_fill(4, theme),
                    "Easy",
                    rating_label(4, theme),
                )),
        );
        let mut rows = col().w_full().gap(SPACE_INLINE);
        for day in self.stats.days.iter().skip(first) {
            rows = rows.child(history_row(
                colors,
                day,
                peak,
                self.collection_start,
                theme,
            ));
        }
        panel.child(rows)
    }

    fn card_counts(&self, colors: Palette, theme: theme::Theme) -> El {
        let totals = &self.totals;
        let counts = [
            ("New", totals.new_cards, queue_text(0, theme)),
            ("Learning", totals.learning_cards, queue_text(1, theme)),
            ("Review", totals.review_cards, queue_text(2, theme)),
            ("Total", totals.total_cards, colors.mauve),
        ];
        let mut cards = row().w_full().gap(SPACE_BLOCK).flex_wrap();
        for (name, value, hue) in counts {
            cards = cards.child(
                col()
                    .gap(SPACE_INLINE)
                    .min_w(104.0)
                    .grow(1.0)
                    .child(dot_label(hue, name, colors.subtext))
                    .child(strong(value.to_string(), 20.0, colors.text)),
            );
        }
        titled(colors, "Cards").child(cards)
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
    text(value).font(TextStyle::new(size, 400.0)).color(ink)
}

fn strong(value: impl Into<String>, size: f32, ink: rune::Color) -> El {
    text(value).font(TextStyle::new(size, 700.0)).color(ink)
}

fn header(colors: Palette) -> El {
    col().child(strong("Statistics", 32.0, colors.text))
}

fn titled(colors: Palette, title: &str) -> El {
    components::panel(colors).child(
        text(title)
            .font(TextStyle::new(16.0, 600.0))
            .color(colors.text),
    )
}

fn empty_chart(colors: Palette) -> El {
    col()
        .min_h(150.0)
        .items_center()
        .justify_center()
        .child(label(EMPTY_CHART_COPY, 14.0, colors.subtext))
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
                .font(TextStyle::new(14.0, 600.0))
                .color(colors.red),
        )
        .child(
            text(error)
                .max_lines(3)
                .font(TextStyle::new(12.0, 400.0))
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
        .child(label(name, 12.0, ink))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a metric names one value and its ink"
)]
fn metric(colors: Palette, name: &str, value: String, hue: rune::Color) -> El {
    col()
        .gap(SPACE_INLINE)
        .min_w(120.0)
        .child(label(name, 12.0, colors.subtext))
        .child(strong(value, 22.0, hue))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a week label needs its date and cell size"
)]
fn week_label(
    week_start: i64,
    previous: i64,
    cell: f32,
    collection_start: i64,
) -> String {
    if cell < 20.0 {
        return String::new();
    }
    let name = month_name(week_start, collection_start);
    if name == month_name(previous, collection_start) {
        String::new()
    } else {
        name
    }
}

fn level_fill(colors: Palette, level: u8) -> rune::Color {
    if level == 0 {
        alpha(colors.surface1, 0.55)
    } else {
        blend(colors.surface1, colors.mauve, f32::from(level) / 4.0)
    }
}

fn legend(colors: Palette) -> El {
    let mut cells = row().items_center().gap(SPACE_INLINE).child(label(
        "Less",
        11.0,
        colors.overlay,
    ));
    for level in 0..=4 {
        cells = cells.child(
            el().w(12.0)
                .h(12.0)
                .radius(3.0)
                .fill(level_fill(colors, level)),
        );
    }
    cells.child(label("More", 11.0, colors.overlay))
}

fn bar_height(value: usize, peak: usize) -> f32 {
    if peak == 0 || value == 0 {
        return 6.0;
    }
    let count = u16::try_from(value).unwrap_or(u16::MAX);
    let top = u16::try_from(peak).unwrap_or(u16::MAX);
    20.0 + 100.0 * f32::from(count) / f32::from(top)
}

const fn bar_hue(value: usize, future: bool, colors: Palette) -> rune::Color {
    if value == 0 {
        colors.surface1
    } else if future {
        colors.green
    } else {
        colors.mauve
    }
}

const fn day_ink(
    index: usize,
    due_text: rune::Color,
    colors: Palette,
) -> rune::Color {
    if index == DAYS.saturating_sub(1) {
        colors.mauve
    } else if index == DAYS {
        due_text
    } else {
        colors.subtext
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one forecast bar needs its day and geometry"
)]
fn forecast_bar(
    colors: Palette,
    day: &ForecastDay,
    index: usize,
    peak: usize,
    bar_width: f32,
    text_size: f32,
    due_text: rune::Color,
    collection_start: i64,
) -> El {
    let future = index >= DAYS;
    let count = if future { day.due } else { Some(day.reviews) };
    let value = count.unwrap_or_default();
    let name = weekday(day.day, collection_start);
    let day_name = if bar_width < 20.0 {
        name.chars().take(1).collect()
    } else {
        name.to_owned()
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_end()
        .gap(SPACE_GROUP)
        .child(label(
            forecast_value_label(count, bar_width),
            text_size,
            if count.is_none() {
                colors.overlay
            } else {
                colors.text
            },
        ))
        .child(
            el().w(bar_width)
                .h(bar_height(value, peak))
                .radius(8.0)
                .fill(bar_hue(value, future, colors)),
        )
        .child(label(day_name, text_size, day_ink(index, due_text, colors)))
}

#[expect(
    clippy::too_many_arguments,
    reason = "one history row needs its day, scale, and dates"
)]
fn history_row(
    colors: Palette,
    day: &DayReviews,
    peak: usize,
    collection_start: i64,
    theme: theme::Theme,
) -> El {
    let mut ratings = row().gap(SPACE_INLINE);
    for index in 0..4 {
        let code = u8::try_from(index).unwrap_or(0).saturating_add(1);
        let count = day.ratings.get(index).copied().unwrap_or_default();
        ratings = ratings.child(
            col()
                .items_center()
                .gap(2.0)
                .child(
                    el().w(6.0)
                        .h(6.0)
                        .radius(3.0)
                        .fill(rating_fill(code, theme)),
                )
                .child(label(
                    count.to_string(),
                    12.0,
                    rating_label(code, theme),
                )),
        );
    }
    let count = u16::try_from(day.reviews).unwrap_or(u16::MAX);
    let top = u16::try_from(peak).unwrap_or(u16::MAX);
    let width = if peak == 0 {
        4.0
    } else {
        4.0 + 44.0 * f32::from(count) / f32::from(top)
    };
    row()
        .w_full()
        .items_center()
        .gap(SPACE_GROUP)
        .child(label(
            short_date(day.day, collection_start),
            11.0,
            colors.subtext,
        ))
        .child(
            text(day.reviews.to_string())
                .w(28.0)
                .font(TextStyle::new(12.0, 700.0))
                .color(colors.text),
        )
        .child(el().w(width).h(8.0).radius(4.0).fill(colors.mauve))
        .child(ratings)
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

    use super::{
        DAYS, ForecastDay, HEATMAP_DAYS, Statistics, build_statistics,
        calendar_week, compact_forecast_value, forecast_days, heatmap_start,
        wall_secs, weekday, weekday_index,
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
}
