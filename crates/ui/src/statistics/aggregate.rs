//! Review history aggregation: day buckets, the heatmap window, and the
//! forecast series.

#[cfg(test)]
use chrono::{Datelike, NaiveDate};
use ranki_model::{RevLog, RevLogKind, Timing};

pub(super) const SECONDS_PER_DAY: i64 = 86_400;
pub(super) const DAYS: usize = 7;
pub(super) const HEATMAP_WEEKS: usize = 24;
pub(super) const HEATMAP_DAYS: usize = HEATMAP_WEEKS * DAYS;
pub(super) const WEEKDAYS: [&str; 7] =
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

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

#[cfg(test)]
mod tests {
    use ranki_model::{Rating, RevLog, RevLogKind};

    use super::{
        DAYS, ForecastDay, HEATMAP_DAYS, Statistics, build_statistics,
        calendar_week, forecast_days, heatmap_start, weekday, weekday_index,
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
    fn accuracy_and_calendar_weeks_stay_short() {
        assert_eq!(Statistics::default().accuracy_percent(), None);
        assert_eq!(calendar_week(0, START), 46);
    }
}
