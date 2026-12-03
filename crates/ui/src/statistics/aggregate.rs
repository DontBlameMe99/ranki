//! Review history aggregation: day buckets, the heatmap window, the retained
//! share of reviews, the answer mix, intervals, hours, and the forecast.

#[cfg(test)]
use chrono::NaiveDate;
use chrono::{DateTime, Datelike};
use ranki_model::{RevLog, RevLogKind, Timing};

pub(super) const SECONDS_PER_DAY: i64 = 86_400;
pub(super) const DAYS: usize = 7;
pub(super) const HEATMAP_WEEKS: usize = 24;
pub(super) const HEATMAP_DAYS: usize = HEATMAP_WEEKS * DAYS;
/// Days the month and the quarter windows cover.
pub(super) const MONTH_DAYS: usize = 30;
pub(super) const QUARTER_DAYS: usize = 91;
/// Least days of review history the screen keeps, so the heatmap and the
/// widest range always have a year to draw.
pub(super) const HISTORY_DAYS: usize = 365;
/// Most days it keeps, so a collection older than twenty years cannot grow
/// the window without bound.
pub(super) const MAX_HISTORY_DAYS: usize = 20 * HISTORY_DAYS;
pub(super) const WEEKDAYS: [&str; 7] =
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// Card states an answer is counted under, by the interval it had before it.
pub(super) const STATES: usize = 3;
pub(super) const STATE_NAMES: [&str; STATES] = ["New", "Young", "Mature"];
/// Interval buckets for review cards, in days.
pub(super) const INTERVALS: usize = 6;
pub(super) const INTERVAL_LABELS: [&str; INTERVALS] =
    ["1d", "2-7d", "8-30d", "1-6m", "6-12m", "1y+"];
const INTERVAL_MAX: [i32; INTERVALS] = [1, 7, 30, 182, 365, i32::MAX];
pub(super) const HOURS: usize = 24;
/// Days of dues the store is asked for, so every range can be drawn.
pub(super) const FORECAST_DAYS: usize = HISTORY_DAYS;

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

/// Answers of one kind, and how many of them were remembered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub passed: usize,
    pub total: usize,
}

impl Tally {
    const fn add(&mut self, passed: bool) {
        self.total = self.total.saturating_add(1);
        if passed {
            self.passed = self.passed.saturating_add(1);
        }
    }

    /// Share of the answers that were not Again.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        percent(self.total, self.total.saturating_sub(self.passed))
    }
}

/// One card state's answers within a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateAnswers {
    /// `Again`, `Hard`, `Good`, and `Easy` counts.
    pub ratings: [usize; 4],
    pub retention: Tally,
}

impl StateAnswers {
    /// Folds one answer into this state's mix.
    fn add(&mut self, answer: Answer) {
        bump(&mut self.ratings, answer.rating);
        if let Some(passed) = answer.retained {
            self.retention.add(passed);
        }
    }

    /// Answers in this state.
    #[must_use]
    pub fn answers(&self) -> usize {
        self.ratings
            .iter()
            .copied()
            .fold(0_usize, usize::saturating_add)
    }
}

/// Review-log totals for one range window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slice {
    pub reviews: usize,
    pub millis: u64,
    /// `Again`, `Hard`, `Good`, and `Easy` counts for every answer.
    pub ratings: [usize; 4],
    /// Answers of cards that were out of learning, and how many stuck.
    pub retention: Tally,
    /// Answers split by the state the card was in.
    pub states: [StateAnswers; STATES],
    /// Review cards by the interval they were given.
    pub intervals: [usize; INTERVALS],
    /// Answers by the local hour they were given.
    pub hours: [usize; HOURS],
}

/// What one answer contributes to a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub millis: u64,
    pub rating: usize,
    pub hour: usize,
    pub state: usize,
    /// The interval bucket a review card landed in.
    pub interval: Option<usize>,
    /// Whether the card was already out of learning, and whether it stuck.
    pub retained: Option<bool>,
}

impl Slice {
    fn add(&mut self, answer: Answer) {
        self.reviews = self.reviews.saturating_add(1);
        self.millis = self.millis.saturating_add(answer.millis);
        bump(&mut self.ratings, answer.rating);
        if let Some(passed) = answer.retained {
            self.retention.add(passed);
        }
        if let Some(state) = self.states.get_mut(answer.state) {
            state.add(answer);
        }
        if let Some(bucket) = answer
            .interval
            .and_then(|index| self.intervals.get_mut(index))
        {
            *bucket = bucket.saturating_add(1);
        }
        if let Some(count) = self.hours.get_mut(answer.hour) {
            *count = count.saturating_add(1);
        }
    }

    /// Answers in this window.
    #[must_use]
    pub fn answers(&self) -> usize {
        self.ratings
            .iter()
            .copied()
            .fold(0_usize, usize::saturating_add)
    }

    /// Seconds spent per answer.
    #[must_use]
    pub fn seconds_per_card(&self) -> Option<u64> {
        self.millis
            .checked_div(u64::try_from(self.answers()).unwrap_or(1))
            .map(|millis| millis.div_euclid(1_000))
    }
}

/// Review history aggregated for the statistics screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Statistics {
    pub reviews_today: usize,
    pub millis_today: u64,
    /// `Again`, `Hard`, `Good`, and `Easy` counts for today.
    pub ratings_today: [usize; 4],
    /// Days ending today, oldest first.
    pub days: Vec<DayReviews>,
    pub streak: usize,
    /// Per range window totals, in [`Range::ALL`] order.
    pub slices: [Slice; 3],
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

    /// Totals for one range window.
    #[must_use]
    pub fn slice(&self, range: Range) -> &Slice {
        let index = Range::ALL
            .iter()
            .position(|candidate| *candidate == range)
            .unwrap_or(0);
        self.slices.get(index).unwrap_or(&self.slices[0])
    }
}

/// Window the time-scoped cards cover, and how finely they split it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    Month,
    Quarter,
    All,
}

impl Range {
    /// Every window, shortest first.
    pub const ALL: [Self; 3] = [Self::Month, Self::Quarter, Self::All];

    /// Days of a `history`-long window this range covers.
    #[must_use]
    pub const fn window(self, history: usize) -> usize {
        match self {
            Self::Month => MONTH_DAYS,
            Self::Quarter => QUARTER_DAYS,
            Self::All => history,
        }
    }

    /// Name of the window in the range picker.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Month => "1 month",
            Self::Quarter => "3 months",
            Self::All => "All time",
        }
    }

    /// Key suffix for the range picker.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::All => "all",
        }
    }
}

/// One bar of the trends chart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrendBucket {
    pub first_day: i64,
    pub last_day: i64,
    pub reviews: usize,
}

/// Review history for one [`Range`]: the chart bars and the rating mix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trend {
    /// Days of history the window actually covers.
    pub days: usize,
    pub reviews: usize,
    /// Bars, oldest first.
    pub buckets: Vec<TrendBucket>,
}

impl Trend {
    /// Reviews per covered day.
    #[must_use]
    pub fn per_day(&self) -> usize {
        self.reviews.checked_div(self.days).unwrap_or(0)
    }
}

/// Buckets the review history of `range`, oldest first.
///
/// Days before the collection existed are left out, so a fresh collection
/// shows a short chart instead of a year of empty bars.
#[must_use]
pub fn trend(days: &[DayReviews], range: Range, start: i64) -> Trend {
    let live = days
        .iter()
        .position(|day| day.day >= 0)
        .unwrap_or(days.len());
    let first = live.max(days.len().saturating_sub(range.window(days.len())));
    let window = days.get(first..).unwrap_or_default();
    let mut trend = Trend {
        days: window.len(),
        ..Trend::default()
    };
    for day in window {
        trend.reviews = trend.reviews.saturating_add(day.reviews);
    }
    trend.buckets = match range {
        Range::Month => window.iter().map(|day| daily_bucket(*day)).collect(),
        Range::Quarter => weekly_buckets(window),
        Range::All => monthly_buckets(window, start),
    };
    trend
}

const fn daily_bucket(day: DayReviews) -> TrendBucket {
    TrendBucket {
        first_day: day.day,
        last_day: day.day,
        reviews: day.reviews,
    }
}

/// Weeks counted back from today, so the last bar always ends today.
fn weekly_buckets(window: &[DayReviews]) -> Vec<TrendBucket> {
    let mut buckets = Vec::with_capacity(window.len().div_ceil(DAYS));
    let mut end = window.len();
    while end > 0 {
        let first = end.saturating_sub(DAYS);
        if let Some(week) = window.get(first..end) {
            buckets.push(span_bucket(week));
        }
        end = first;
    }
    buckets.reverse();
    buckets
}

/// Calendar months, so the labels name the months a reader expects.
fn monthly_buckets(window: &[DayReviews], start: i64) -> Vec<TrendBucket> {
    let mut buckets: Vec<TrendBucket> = Vec::new();
    let mut open: Option<(i32, u32)> = None;
    for day in window {
        let month = month_key(day.day, start);
        if open != month || buckets.is_empty() {
            buckets.push(daily_bucket(*day));
            open = month;
        } else if let Some(bucket) = buckets.last_mut() {
            bucket.last_day = day.day;
            bucket.reviews = bucket.reviews.saturating_add(day.reviews);
        }
    }
    buckets
}

fn span_bucket(days: &[DayReviews]) -> TrendBucket {
    let Some(first) = days.first() else {
        return TrendBucket::default();
    };
    let mut bucket = TrendBucket {
        first_day: first.day,
        last_day: first.day,
        reviews: 0,
    };
    for day in days {
        bucket.last_day = bucket.last_day.max(day.day);
        bucket.reviews = bucket.reviews.saturating_add(day.reviews);
    }
    bucket
}

fn month_key(day: i64, start: i64) -> Option<(i32, u32)> {
    timestamp_of(day, start).map(|stamp| (stamp.year(), stamp.month()))
}

/// Midnight UTC of an Anki day, dated from the collection's creation.
const fn timestamp_of(day: i64, start: i64) -> Option<DateTime<chrono::Utc>> {
    let secs = start.saturating_add(day.saturating_mul(SECONDS_PER_DAY));
    DateTime::from_timestamp(secs, 0)
}

/// A day as `Mar 03, 2026`.
#[must_use]
pub fn day_date(day: i64, start: i64) -> String {
    timestamp_of(day, start).map_or_else(
        || format!("Day {day}"),
        |date| date.format("%b %d, %Y").to_string(),
    )
}

/// A day as `Mar 03`.
#[must_use]
pub fn short_date(day: i64, start: i64) -> String {
    timestamp_of(day, start).map_or_else(
        || format!("Day {day}"),
        |date| date.format("%b %d").to_string(),
    )
}

/// The month a day falls in, as `Mar`.
#[must_use]
pub fn month_name(day: i64, start: i64) -> String {
    timestamp_of(day, start)
        .map_or_else(String::new, |date| date.format("%b").to_string())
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

/// A day count as the epoch-day math stores it.
fn days_i64(days: usize) -> i64 {
    i64::try_from(days).unwrap_or(i64::MAX)
}

/// An empty window of `len` days, oldest first.
pub(super) fn empty_days(len: usize) -> Vec<DayReviews> {
    vec![DayReviews::default(); len]
}

/// Anki numbers days from the collection's creation time, not from midnight.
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

/// One bar of the forecast: the cards due over one day, one week, or one
/// month, whichever keeps the plot readable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DueBar {
    pub first_day: i64,
    pub last_day: i64,
    pub due: usize,
}

impl DueBar {
    /// One bar holds exactly one day.
    #[must_use]
    pub const fn is_day(&self) -> bool {
        self.first_day == self.last_day
    }
}

/// Days a forecast bar spans for a horizon.
#[must_use]
pub const fn forecast_step(horizon: usize) -> usize {
    if horizon > QUARTER_DAYS {
        30
    } else if horizon > MONTH_DAYS {
        DAYS
    } else {
        1
    }
}

/// Buckets the due counts of `horizon` days into forecast bars.
#[must_use]
pub fn due_bars(due: &[usize], today: i64, horizon: usize) -> Vec<DueBar> {
    let step = forecast_step(horizon);
    let wanted = horizon.div_ceil(step).max(1);
    let mut bars = Vec::with_capacity(wanted);
    for index in 0..wanted {
        let first = index.saturating_mul(step);
        let count = due
            .iter()
            .skip(first)
            .take(step)
            .copied()
            .fold(0_usize, usize::saturating_add);
        let last = first
            .saturating_add(step)
            .saturating_sub(1)
            .min(due.len().saturating_sub(1))
            .max(first);
        bars.push(DueBar {
            first_day: today.saturating_add(i64::try_from(first).unwrap_or(0)),
            last_day: today.saturating_add(i64::try_from(last).unwrap_or(0)),
            due: count,
        });
    }
    bars
}

/// Aggregates a full review log using Anki's day boundaries.
#[must_use]
pub fn build_statistics_timed(
    history: &[RevLog],
    timing: &Timing,
    offset_secs: i32,
) -> Statistics {
    let today = i64::from(timing.days_elapsed);
    build_statistics_impl(history, today, offset_secs, |timestamp| {
        today.saturating_sub(i64::from(timing.elapsed_days_since(timestamp)))
    })
}

/// Aggregates a full review log with fixed 86400-second days.
#[must_use]
pub fn build_statistics(
    history: &[RevLog],
    now_secs: i64,
    collection_start_secs: i64,
) -> Statistics {
    build_statistics_impl(
        history,
        day_number(now_secs, collection_start_secs),
        0,
        |timestamp| day_number(timestamp, collection_start_secs),
    )
}

/// Days of history the screen keeps: from the oldest answer to today, never
/// fewer than a year and never more than [`MAX_HISTORY_DAYS`].
fn kept_days(
    history: &[RevLog],
    today: i64,
    day_of: &impl Fn(i64) -> i64,
) -> usize {
    let oldest = history
        .iter()
        .filter(|log| {
            !matches!(log.kind, RevLogKind::Manual | RevLogKind::Rescheduled)
        })
        .map(|log| day_of(log.id.div_euclid(1_000)))
        .filter(|day| *day <= today)
        .min();
    let span = oldest.map_or(1, |day| {
        usize::try_from(today.saturating_sub(day).saturating_add(1))
            .unwrap_or(MAX_HISTORY_DAYS)
    });
    span.clamp(HISTORY_DAYS, MAX_HISTORY_DAYS)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one pass needs the history, today, and how to read a day"
)]
fn build_statistics_impl(
    history: &[RevLog],
    today: i64,
    offset_secs: i32,
    day_of: impl Fn(i64) -> i64,
) -> Statistics {
    let mut days = empty_days(kept_days(history, today, &day_of));
    let last = days.len().saturating_sub(1);
    for (index, day) in days.iter_mut().enumerate() {
        let remaining = last.saturating_sub(index);
        day.day = today.saturating_sub(i64::try_from(remaining).unwrap_or(0));
    }
    let mut summary = Statistics::default();
    for log in history {
        tally(&mut summary, &mut days, log, today, offset_secs, &day_of);
    }
    summary.days = days;
    summary.streak = ranki_model::review_streak(history, &day_of, today);
    summary
}

/// Longest interval a card keeps while it is young, in days. Past it, the
/// card is mature.
pub(super) const YOUNG_DAYS: i32 = 20;

/// The state a card was in when it was answered, from its interval before.
const fn state_of(log: &RevLog) -> usize {
    if log.last_interval <= 0 {
        0
    } else if log.last_interval <= YOUNG_DAYS {
        1
    } else {
        2
    }
}

/// What each card state means, for the tooltips that name one.
pub(super) const fn state_help(state: usize) -> &'static str {
    match state {
        0 => "Answers on cards you had not seen yet.",
        1 => "Answers on cards with intervals of 20 days or less.",
        _ => "Answers on cards with intervals over 20 days.",
    }
}

/// The bucket a review card's new interval falls in.
fn interval_bucket(interval: i32) -> usize {
    INTERVAL_MAX
        .iter()
        .position(|limit| interval <= *limit)
        .unwrap_or(INTERVALS.saturating_sub(1))
}

/// The local hour a log was written in.
fn hour_of(stamp_secs: i64, offset_secs: i32) -> usize {
    let local = stamp_secs.saturating_sub(i64::from(offset_secs));
    usize::try_from(local.div_euclid(3_600).rem_euclid(24)).unwrap_or(0)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one log needs its whole aggregation context"
)]
fn tally(
    summary: &mut Statistics,
    days: &mut [DayReviews],
    log: &RevLog,
    today: i64,
    offset_secs: i32,
    day_of: &impl Fn(i64) -> i64,
) {
    if matches!(log.kind, RevLogKind::Manual | RevLogKind::Rescheduled) {
        return;
    }
    let stamp = log.id.div_euclid(1_000);
    let day = day_of(stamp);
    let millis = u64::from(log.time_ms);
    let rating = usize::from(log.ease.saturating_sub(1).min(3));
    let offset = today.saturating_sub(day);
    if day <= today && offset < days_i64(days.len()) {
        let back = usize::try_from(offset).unwrap_or(days.len());
        add_review(days, back, millis, rating);
    }
    if day == today {
        summary.reviews_today = summary.reviews_today.saturating_add(1);
        summary.millis_today = summary.millis_today.saturating_add(millis);
        bump(&mut summary.ratings_today, rating);
    }
    if day > today {
        return;
    }
    let schedulable =
        matches!(log.kind, RevLogKind::Review | RevLogKind::Relearn);
    let passed = log.ease > 1;
    let answer = Answer {
        millis,
        rating,
        hour: hour_of(stamp, offset_secs),
        state: state_of(log),
        interval: (schedulable && log.interval > 0)
            .then(|| interval_bucket(log.interval)),
        retained: schedulable.then_some(passed),
    };
    for (index, range) in Range::ALL.iter().enumerate() {
        if offset >= days_i64(range.window(days.len())) {
            continue;
        }
        if let Some(slice) = summary.slices.get_mut(index) {
            slice.add(answer);
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one day bucket needs its source values"
)]
fn add_review(
    days: &mut [DayReviews],
    back: usize,
    millis: u64,
    rating: usize,
) {
    let index = days.len().saturating_sub(1).saturating_sub(back);
    let Some(day) = days.get_mut(index) else {
        return;
    };
    day.reviews = day.reviews.saturating_add(1);
    day.millis = day.millis.saturating_add(millis);
    bump(&mut day.ratings, rating);
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use ranki_model::{Rating, RevLog, RevLogKind};

    use super::{
        DAYS, DayReviews, HEATMAP_DAYS, HISTORY_DAYS, MONTH_DAYS, QUARTER_DAYS,
        Range, Statistics, Tally, Trend, YOUNG_DAYS, build_statistics,
        build_statistics_impl, calendar_week, due_bars, empty_days,
        forecast_step, heatmap_start, state_help, trend, weekday_index,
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
        assert_eq!(summary.slice(Range::Month).reviews, 4);
        assert_eq!(summary.streak, 2);
        assert_eq!(summary.days.last().unwrap().reviews, 3);
    }

    #[test]
    fn manual_logs_are_not_reviews() {
        let mut entry = log(0, Rating::Good, 100);
        entry.kind = RevLogKind::Manual;
        let summary = build_statistics(&[entry], START, START);
        assert_eq!(summary.slice(Range::Month).reviews, 0);
        assert_eq!(summary.reviews_today, 0);
    }

    #[test]
    fn heatmap_starts_on_sunday() {
        let oldest = 6 - i64::try_from(HEATMAP_DAYS - 1).unwrap();
        let start = heatmap_start(oldest, START);
        assert_eq!(weekday_index(start, START), 0);
        assert!(start <= oldest);
    }

    #[test]
    fn accuracy_and_calendar_weeks_stay_short() {
        assert_eq!(Statistics::default().accuracy_percent(), None);
        assert_eq!(calendar_week(0, START), 46);
    }

    fn history(reviews: usize) -> Vec<DayReviews> {
        let mut days = empty_days(HISTORY_DAYS);
        for (index, day) in days.iter_mut().enumerate() {
            day.day = i64::try_from(index).unwrap_or(0);
            day.reviews = reviews;
            day.ratings = [0, 0, reviews, 0];
        }
        days
    }

    #[test]
    fn a_month_of_trends_is_one_bar_a_day() {
        let days = history(2);
        let month = trend(&days, Range::Month, START);
        assert_eq!(month.days, 30);
        assert_eq!(month.reviews, 60);
        assert_eq!(month.per_day(), 2);
        assert_eq!(month.buckets.len(), 30);
        assert_eq!(month.buckets.first().map(|it| it.first_day), Some(335));
        assert_eq!(month.buckets.last().map(|it| it.last_day), Some(364));
    }

    #[test]
    fn a_quarter_of_trends_is_weeks_ending_today() {
        let quarter = trend(&history(1), Range::Quarter, START);
        assert_eq!(quarter.days, 91);
        assert_eq!(quarter.buckets.len(), 13);
        assert_eq!(quarter.buckets.first().map(|it| it.first_day), Some(274));
        assert_eq!(quarter.buckets.last().map(|it| it.first_day), Some(358));
        assert_eq!(quarter.buckets.last().map(|it| it.last_day), Some(364));
    }

    #[test]
    fn all_time_trends_are_calendar_months() {
        let all = trend(&history(1), Range::All, START);
        assert_eq!(all.days, HISTORY_DAYS);
        assert_eq!(all.buckets.len(), 13, "a year of study spans 13 months");
        assert_eq!(
            all.buckets.iter().fold(0_usize, |sum, bucket| sum
                .saturating_add(bucket.reviews)),
            HISTORY_DAYS
        );
    }

    #[test]
    fn trends_stop_at_the_day_the_collection_was_created() {
        let mut days = empty_days(HISTORY_DAYS);
        for (index, day) in days.iter_mut().enumerate() {
            day.day = i64::try_from(index).unwrap_or(0)
                - i64::try_from(HISTORY_DAYS - 4).unwrap_or(0);
            day.reviews = 1;
        }
        let month = trend(&days, Range::Month, START);
        assert_eq!(month.days, 4);
        assert_eq!(month.buckets.len(), 4);
        assert_eq!(month.reviews, 4);
    }

    #[test]
    fn retention_counts_only_cards_out_of_learning() {
        let mut learn = log(0, Rating::Good, 100);
        learn.kind = RevLogKind::Learn;
        let mut relearn = log(0, Rating::Again, 100);
        relearn.kind = RevLogKind::Relearn;
        relearn.last_interval = 30;
        let review = log(0, Rating::Hard, 100);
        let summary = build_statistics(&[learn, relearn, review], START, START);
        let slice = summary.slice(Range::Month);
        assert_eq!(slice.answers(), 3, "every answer counts in the mix");
        assert_eq!(
            slice.states[2].retention,
            Tally {
                passed: 0,
                total: 1
            },
            "a relearning lapse still counts as a review"
        );
        assert_eq!(slice.retention.percent(), Some(50));
    }

    #[test]
    fn answers_split_by_the_state_the_card_was_in() {
        let mut new = log(0, Rating::Good, 100);
        new.kind = RevLogKind::Learn;
        let mut young = log(0, Rating::Again, 100);
        young.last_interval = 20;
        let mut mature = log(0, Rating::Good, 100);
        mature.last_interval = 21;
        let summary = build_statistics(&[new, young, mature], START, START);
        let states = summary.slice(Range::Month).states;
        assert_eq!(states[0].answers(), 1, "learning steps");
        assert_eq!(states[1].answers(), 1, "young is up to 20 days");
        assert_eq!(states[2].answers(), 1, "mature from 21 days");
        assert_eq!(states[1].retention.percent(), Some(0));
        assert_eq!(states[0].retention.total, 0, "no retention to count");
    }

    #[test]
    fn the_state_help_names_the_interval_it_splits_on() {
        let young = format!("{YOUNG_DAYS} days");
        assert!(state_help(1).contains(&young), "{}", state_help(1));
        assert!(state_help(2).contains(&young), "{}", state_help(2));
    }

    #[test]
    fn intervals_land_in_readable_buckets() {
        for (interval, bucket) in [
            (1, 0),
            (2, 1),
            (7, 1),
            (8, 2),
            (30, 2),
            (31, 3),
            (182, 3),
            (183, 4),
            (365, 4),
            (366, 5),
        ] {
            let mut entry = log(0, Rating::Good, 100);
            entry.interval = interval;
            let summary = build_statistics(&[entry], START, START);
            let intervals = summary.slice(Range::Month).intervals;
            assert_eq!(
                intervals.iter().position(|count| *count == 1),
                Some(bucket),
                "interval {interval} days"
            );
        }
    }

    #[test]
    fn hours_use_the_local_clock() {
        let entry = log(0, Rating::Good, 100);
        let utc = build_statistics(from_ref(&entry), START, START);
        let local = build_statistics_impl(&[entry], 0, 2 * 3_600, |_| 0);
        let utc_hour = utc
            .slice(Range::Month)
            .hours
            .iter()
            .position(|count| *count == 1)
            .unwrap_or_default();
        let local_hour = local
            .slice(Range::Month)
            .hours
            .iter()
            .position(|count| *count == 1)
            .unwrap_or_default();
        assert_eq!(
            local_hour,
            utc_hour.saturating_add(24).saturating_sub(2) % 24,
            "two hours west moves the stamp two hours earlier"
        );
    }

    #[test]
    fn slices_cover_their_own_window() {
        let logs = [
            log(0, Rating::Good, 1_000),
            log(100, Rating::Good, 1_000),
            log(150, Rating::Good, 1_000),
            log(200, Rating::Good, 1_000),
        ];
        let summary = build_statistics(&logs, START + 200 * 86_400, START);
        assert_eq!(summary.slice(Range::Month).reviews, 1, "only day 200");
        assert_eq!(
            summary.slice(Range::Quarter).reviews,
            2,
            "days 150 and 200"
        );
        assert_eq!(summary.slice(Range::All).reviews, 4);
        assert_eq!(summary.slice(Range::All).retention.total, 4);
    }

    #[test]
    fn a_forecast_buckets_days_weeks_and_months() {
        let due: Vec<usize> = (1..=HISTORY_DAYS).collect();
        let month = due_bars(&due, 0, MONTH_DAYS);
        assert_eq!(month.len(), MONTH_DAYS);
        assert_eq!(month.first().map(|bar| bar.due), Some(1));
        assert_eq!(month.last().map(|bar| bar.last_day), Some(29));
        let quarter = due_bars(&due, 0, QUARTER_DAYS);
        assert_eq!(quarter.len(), 13, "91 days is thirteen weeks");
        assert_eq!(
            quarter
                .iter()
                .fold(0_usize, |sum, bar| sum.saturating_add(bar.due)),
            due.iter().take(QUARTER_DAYS).sum::<usize>(),
            "no card is dropped"
        );
        let all = due_bars(&due, 0, Range::All.window(HISTORY_DAYS));
        assert_eq!(all.len(), 13, "a year is thirteen months of dues");
        assert_eq!(forecast_step(MONTH_DAYS), 1);
        assert_eq!(forecast_step(QUARTER_DAYS), DAYS);
        assert_eq!(forecast_step(Range::All.window(HISTORY_DAYS)), 30);

        // A store that returns fewer days than the horizon still draws.
        for bar in due_bars(&[], 0, Range::All.window(HISTORY_DAYS)) {
            assert!(
                bar.last_day >= bar.first_day,
                "a short forecast never ends before it starts"
            );
        }
    }

    #[test]
    fn all_time_reaches_past_a_year_of_history() {
        let now = START.saturating_add(400 * 86_400);
        let summary = build_statistics(
            &[log(0, Rating::Good, 1_000), log(400, Rating::Good, 1_000)],
            now,
            START,
        );
        assert_eq!(
            summary.days.len(),
            401,
            "the window starts at the first answer"
        );
        assert_eq!(
            summary.slice(Range::Month).reviews,
            1,
            "the month keeps today"
        );
        assert_eq!(summary.slice(Range::All).reviews, 2, "all time keeps both");
        assert_eq!(summary.slice(Range::All).retention.total, 2);
        let all = trend(&summary.days, Range::All, START);
        assert_eq!(all.days, 401, "the chart reaches the oldest answer");
        assert!(
            all.buckets.len() > 13,
            "a year and a month is more than thirteen months"
        );
    }

    #[test]
    fn the_trend_covers_its_window() {
        let month = trend(&history(10), Range::Month, START);
        assert_eq!(month.reviews, 300);
        assert_eq!(month.per_day(), 10);
        assert_eq!(Trend::default().per_day(), 0);
    }
}
