//! The review history the headless tooling renders for the statistics screen.

use ranki_model::{DeckStats, Rating, RevLog, RevLogKind};

use crate::app::State as AppState;

use super::aggregate::{
    FORECAST_DAYS, HISTORY_DAYS, SECONDS_PER_DAY, build_statistics,
};

/// A year of study, ending today, so the charts have something to draw.
const START: i64 = 1_735_689_600;
/// Extra answers a month carries, so the yearly chart has a shape.
const MONTH_SHAPE: [usize; 12] = [24, 16, 36, 28, 12, 6, 2, 9, 16, 22, 30, 38];
/// The hour of the day the first answer lands on.
const FIRST_HOUR: i64 = 8;
/// Milliseconds the first answer of a day takes.
const BASE_MS: u32 = 2_400;
/// Milliseconds each weekday adds to a day's answers.
const WEEKDAY_MS: u32 = 120;
/// Milliseconds each later answer adds.
const ANSWER_MS: u32 = 90;

pub fn seed_scene(state: &mut AppState) {
    let cache = &mut state.statistics;
    let last_day = i64::try_from(HISTORY_DAYS - 1).unwrap_or(0);
    let now = START
        .saturating_add(last_day.saturating_mul(SECONDS_PER_DAY))
        .saturating_add(12 * 3_600);
    cache.collection_start = START;
    cache.error = None;
    cache.hover = None;
    cache.selected_day = None;
    cache.selected_bar = None;
    cache.stats = build_statistics(&history(), now, START);
    cache.totals = DeckStats {
        new_cards: 26,
        learning_cards: 11,
        review_cards: 372,
        total_cards: 409,
    };
    cache.forecast = forecast();
    cache.forecast_done_today = 9;
}

/// One log per answer, spread over the year with a day-to-day rhythm.
fn history() -> Vec<RevLog> {
    let mut logs = Vec::new();
    for day in 0..HISTORY_DAYS {
        for index in 0..answers_on(day) {
            logs.push(log(day, index));
        }
    }
    logs
}

fn log(day: usize, index: usize) -> RevLog {
    let roll = roll(day, index);
    let (kind, last_interval, interval) = schedule(roll);
    RevLog {
        id: stamp(day, index)
            .saturating_mul(1_000)
            .saturating_add(number(index)),
        card_id: 1_000_i64.saturating_add(number(day.rem_euclid(120))),
        usn: 0,
        ease: rating(roll, index).code(),
        interval,
        last_interval,
        factor: 2_500,
        time_ms: millis(day, index),
        kind,
    }
}

/// A count as the epoch seconds, days, or ids the log stores.
fn number(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(0)
}

/// A count as a small number the millisecond field can hold.
fn small(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// A stable pseudo-random number for one answer.
fn roll(day: usize, index: usize) -> i64 {
    number(day)
        .saturating_mul(31)
        .saturating_add(number(index).saturating_mul(17))
        .rem_euclid(100)
}

/// When the answer happened, in seconds since the epoch.
fn stamp(day: usize, index: usize) -> i64 {
    START
        .saturating_add(number(day).saturating_mul(SECONDS_PER_DAY))
        .saturating_add(hour(day, index).saturating_mul(3_600))
        .saturating_add(number(index.rem_euclid(60)).saturating_mul(60))
}

/// The hour of the day the answer lands on.
fn hour(day: usize, index: usize) -> i64 {
    FIRST_HOUR
        .saturating_add(number(day.rem_euclid(3)))
        .saturating_add(number(index.rem_euclid(12)))
}

/// How long the answer took, in milliseconds.
fn millis(day: usize, index: usize) -> u32 {
    BASE_MS
        .saturating_add(small(day.rem_euclid(7)).saturating_mul(WEEKDAY_MS))
        .saturating_add(small(index.rem_euclid(11)).saturating_mul(ANSWER_MS))
}

/// Answers a day: a weekday rhythm with rest days and busier months.
fn answers_on(day: usize) -> usize {
    if day.rem_euclid(9) == 7 {
        return 0;
    }
    let weekday = day.rem_euclid(7);
    let month = day.div_euclid(30).rem_euclid(12);
    let wave = day.rem_euclid(23);
    24_usize
        .saturating_add(weekday.saturating_mul(6))
        .saturating_add(wave.saturating_mul(3))
        .saturating_add(MONTH_SHAPE.get(month).copied().unwrap_or(0))
}

/// Kind of answer, and the intervals either side of it.
fn schedule(roll: i64) -> (RevLogKind, i32, i32) {
    if roll < 8 {
        return (RevLogKind::Learn, 0, 0);
    }
    let (last, growth) = if roll < 40 {
        (
            1_i64.saturating_add(roll.rem_euclid(18)),
            roll.rem_euclid(5),
        )
    } else if roll < 92 {
        (
            21_i64.saturating_add(roll.rem_euclid(200)),
            roll.rem_euclid(60),
        )
    } else {
        (
            220_i64.saturating_add(roll.rem_euclid(160)),
            roll.rem_euclid(90),
        )
    };
    (
        RevLogKind::Review,
        days(last),
        days(last.saturating_add(1).saturating_add(growth)),
    )
}

/// A day count as the log's interval field stores it.
fn days(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// Mostly Good, with the occasional lapse.
fn rating(roll: i64, index: usize) -> Rating {
    let slot = roll
        .saturating_add(number(index).saturating_mul(7))
        .rem_euclid(100);
    if slot < 9 {
        Rating::Again
    } else if slot < 21 {
        Rating::Hard
    } else if slot < 88 {
        Rating::Good
    } else {
        Rating::Easy
    }
}

/// Cards coming due, calm on weekends and busier a few weeks out.
fn forecast() -> Vec<usize> {
    (0..FORECAST_DAYS)
        .map(|day| {
            let base =
                16_usize.saturating_add(day.saturating_mul(7).rem_euclid(23));
            if day.rem_euclid(7) == 6 {
                base.checked_div(3).unwrap_or_default()
            } else {
                base
            }
        })
        .collect()
}
