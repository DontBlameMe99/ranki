use ranki_model::{DeckStats, Rating, RevLog, RevLogKind};

use crate::app::State as AppState;

use super::aggregate::{
    FORECAST_DAYS, HISTORY_DAYS, SECONDS_PER_DAY, build_statistics,
};

const START: i64 = 1_735_689_600;
const MONTH_SHAPE: [usize; 12] = [24, 16, 36, 28, 12, 6, 2, 9, 16, 22, 30, 38];
const FIRST_HOUR: i64 = 8;
const BASE_MS: u32 = 2_400;
const WEEKDAY_MS: u32 = 120;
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

fn number(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(0)
}

fn small(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

fn roll(day: usize, index: usize) -> i64 {
    number(day)
        .saturating_mul(31)
        .saturating_add(number(index).saturating_mul(17))
        .rem_euclid(100)
}

fn stamp(day: usize, index: usize) -> i64 {
    START
        .saturating_add(number(day).saturating_mul(SECONDS_PER_DAY))
        .saturating_add(hour(day, index).saturating_mul(3_600))
        .saturating_add(number(index.rem_euclid(60)).saturating_mul(60))
}

fn hour(day: usize, index: usize) -> i64 {
    FIRST_HOUR
        .saturating_add(number(day.rem_euclid(3)))
        .saturating_add(number(index.rem_euclid(12)))
}

fn millis(day: usize, index: usize) -> u32 {
    BASE_MS
        .saturating_add(small(day.rem_euclid(7)).saturating_mul(WEEKDAY_MS))
        .saturating_add(small(index.rem_euclid(11)).saturating_mul(ANSWER_MS))
}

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

fn days(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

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
