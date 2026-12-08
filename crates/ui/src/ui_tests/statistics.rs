//! Statistics screen: totals, heatmap, forecast and the responsive
//! layout.

use super::{
    Fixture, Rt, click_key, no_save, press, runtime_at, seed, start_review,
};
use crate::app::{UiAction, View, dispatch};
use crate::statistics::{Range, Slice, StateAnswers, Tally};
use crate::theme::{self, Space};
use rune::{Key, Mods};
use std::collections::HashSet;

#[test]
fn opening_statistics_fills_the_collection_totals() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::Statistics);
    assert_eq!(f.rt.state.statistics.totals.total_cards, 3);
    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    assert!(texts.iter().any(|value| value == "Total"));
    assert!(texts.iter().any(|value| value == "3"));
    Ok(())
}

#[test]
fn statistics_opens_from_review_too() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    start_review(&mut f);
    assert_eq!(f.rt.state.view, View::Review);
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    assert_eq!(f.rt.state.view, View::Statistics, "t opens statistics");
    Ok(())
}

const STAT_TOLERANCE: f32 = 1.0;
const HEATMAP_DAYS: usize = 168;

fn statistics_fixture(count: usize) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    f.rt.state.options.paths.collection = f.dir.path().join("collection.anki2");
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    f.rt.frame(0.8);
    assert_eq!(f.rt.state.view, View::Statistics, "t opens statistics");
    Ok(f)
}

fn statistics_fixture_at(
    count: usize,
    viewport: (f32, f32),
) -> Result<Fixture, String> {
    let mut f = seed(count, no_save())?;
    let state = f.rt.state;
    f.rt = runtime_at(state, viewport);
    f.rt.state.options.paths.collection = f.dir.path().join("collection.anki2");
    press(&mut f.rt, Key::Text("t".into()), Mods::default());
    f.rt.frame(0.8);
    assert_eq!(f.rt.state.view, View::Statistics, "t opens statistics");
    Ok(f)
}

fn stats_elements(rt: &Rt) -> Vec<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .collect()
}

pub(super) fn stats_element(rt: &Rt, key: &str) -> rune::ElementInfo {
    stats_elements(rt)
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element with key {key}"))
}

pub(super) fn stats_descendants(
    rt: &Rt,
    parent: &rune::ElementInfo,
) -> Vec<rune::ElementInfo> {
    let prefix = format!("{}/", parent.path);
    stats_elements(rt)
        .into_iter()
        .filter(|element| element.path.starts_with(&prefix))
        .collect()
}

pub(super) fn assert_close(actual: f32, expected: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= STAT_TOLERANCE,
        "{label}: expected {expected} +/- {STAT_TOLERANCE}, got {actual}"
    );
}

/// A statistics card spans the phone page between its side gutters.
fn assert_phone_card_edges(rt: &Rt, key: &str) {
    let card = stats_element(rt, key);
    let page_x = theme::page_padding(true).0.px();
    assert_close(card.rect[0], page_x, &format!("{key} x"));
    assert_close(card.rect[2], 390.0 - 2.0 * page_x, &format!("{key} width"));
}

pub(super) fn assert_fill(color: rune::Color, expected: &str, label: &str) {
    assert_eq!(color.hex(), expected, "{label} fill");
}

pub(super) fn assert_border(
    color: Option<rune::Color>,
    expected: &str,
    label: &str,
) {
    assert_eq!(
        color.map(rune::Color::hex).as_deref(),
        Some(expected),
        "{label} border"
    );
}

#[test]
fn t_key_opens_statistics_with_real_totals() -> Result<(), String> {
    let f = statistics_fixture(5)?;
    assert_eq!(f.rt.state.statistics.totals.total_cards, 5);
    let texts: Vec<String> = stats_elements(&f.rt)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(texts.iter().any(|value| value == "Total"));
    assert!(texts.iter().any(|value| value == "5"));
    Ok(())
}

#[test]
fn statistics_title_is_keyed_and_uses_the_spec_size() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let title = stats_element(&f.rt, "stats-page-title");
    let text = stats_descendants(&f.rt, &title)
        .into_iter()
        .find(|element| element.text.as_deref() == Some("Statistics"));
    assert!(text.is_some(), "the title group contains its text");
    let title_text = text.expect("checked above");
    assert_eq!(title_text.text.as_deref(), Some("Statistics"));
    let style = title_text
        .text_style
        .expect("title text has a resolved style");
    assert_close(style.size, 28.0, "title size");
    Ok(())
}

#[test]
fn statistics_cards_match_the_spec_geometry_and_palette() -> Result<(), String>
{
    let f = statistics_fixture(1)?;
    for key in [
        "stats-card-activity",
        "stats-card-forecast",
        "stats-card-cards",
    ] {
        let card = stats_element(&f.rt, key);
        assert_close(card.rect[0], 264.0, &format!("{key} x"));
        assert_close(card.rect[2], 984.0, &format!("{key} width"));
        assert_close(card.radius, 20.0, &format!("{key} radius"));
        assert_fill(card.fill, "#1e1e2eff", key);
        assert_border(card.border_color, "#313244ff", key);
    }
    let wide = statistics_fixture_at(1, (1920.0, 1080.0))?;
    let card = stats_element(&wide.rt, "stats-card-activity");
    assert_close(
        card.rect[2],
        theme::page_width(1920.0, theme::NAV_WIDTH),
        "wide card width",
    );
    Ok(())
}

#[test]
fn statistics_heatmap_has_168_keyed_cells_with_spec_spacing()
-> Result<(), String> {
    let f = statistics_fixture(1)?;
    stats_element(&f.rt, "statistics-heatmap-grid");
    let cells: Vec<rune::ElementInfo> = stats_elements(&f.rt)
        .into_iter()
        .filter(|element| {
            element.key.as_deref().is_some_and(|key| {
                key.strip_prefix("statistics-heatmap-")
                    .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
            })
        })
        .collect();
    assert_eq!(cells.len(), 168, "24 weeks of 7 days");
    let mut unique = HashSet::new();
    for cell in &cells {
        unique.insert(cell.key.as_deref());
    }
    assert_eq!(unique.len(), 168, "every heatmap key is distinct");

    let mut rects = Vec::with_capacity(168);
    for index in 0..168 {
        let cell = stats_element(&f.rt, &format!("statistics-heatmap-{index}"));
        assert_close(cell.rect[2], 28.0, &format!("cell {index} width"));
        assert_close(cell.rect[3], 28.0, &format!("cell {index} height"));
        assert_close(cell.radius, 8.0, &format!("cell {index} radius"));
        rects.push(cell.rect);
    }
    for (index, current) in rects.iter().enumerate() {
        let below = index + 1;
        if below < rects.len() && below % 7 != 0 {
            assert_close(
                rects[below][1] - (current[1] + current[3]),
                Space::GROUP.px(),
                &format!("cell {index} vertical gap"),
            );
        }
        let right = index + 7;
        if right < rects.len() {
            assert_close(
                rects[right][0] - (current[0] + current[2]),
                Space::GROUP.px(),
                &format!("cell {index} horizontal gap"),
            );
        }
    }
    Ok(())
}

#[test]
fn statistics_legend_swatches_match_the_spec_size() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    for index in 0..5 {
        let swatch =
            stats_element(&f.rt, &format!("stats-legend-swatch-{index}"));
        assert_close(swatch.rect[2], 14.0, &format!("swatch {index} width"));
        assert_close(swatch.rect[3], 14.0, &format!("swatch {index} height"));
        assert_close(swatch.radius, 4.0, &format!("swatch {index} radius"));
    }
    Ok(())
}

#[test]
fn statistics_kpis_are_keyed_in_vertical_order() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let keys = ["stats-kpi-streak", "stats-kpi-accuracy", "stats-kpi-time"];
    let ys: Vec<f32> = keys
        .iter()
        .map(|key| stats_element(&f.rt, key).rect[1])
        .collect();
    assert_eq!(ys.len(), 3);
    assert!(ys[0] + STAT_TOLERANCE < ys[1], "streak above accuracy");
    assert!(ys[1] + STAT_TOLERANCE < ys[2], "accuracy above time");

    Ok(())
}

#[test]
fn statistics_tiles_match_the_spec_insets() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    for key in [
        "stats-tile-new",
        "stats-tile-learning",
        "stats-tile-review",
        "stats-tile-total",
    ] {
        let tile = stats_element(&f.rt, key);
        assert_close(tile.radius, 12.0, &format!("{key} radius"));
        assert_fill(tile.fill, "#181825ff", key);
        let children: Vec<rune::ElementInfo> = stats_descendants(&f.rt, &tile)
            .into_iter()
            .filter(|element| element.rect[2] > 0.0 && element.rect[3] > 0.0)
            .collect();
        assert!(!children.is_empty(), "{key} has laid-out children");
        let left = children
            .iter()
            .map(|element| element.rect[0])
            .fold(f32::INFINITY, f32::min);
        let top = children
            .iter()
            .map(|element| element.rect[1])
            .fold(f32::INFINITY, f32::min);
        assert_close(
            left - tile.rect[0],
            20.0,
            &format!("{key} horizontal inset"),
        );
        assert_close(
            top - tile.rect[1],
            16.0,
            &format!("{key} vertical inset"),
        );
    }
    Ok(())
}

#[test]
fn statistics_keys_are_unique() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let keys: Vec<String> = stats_elements(&f.rt)
        .into_iter()
        .filter_map(|element| element.key)
        .filter(|key| {
            key.starts_with("stats-") || key.starts_with("statistics-")
        })
        .collect();
    assert!(!keys.is_empty(), "statistics keys are present");
    let mut seen = HashSet::new();
    for key in keys {
        assert!(seen.insert(key.clone()), "duplicate key {key}");
    }
    Ok(())
}

#[test]
fn statistics_phone_layout_keeps_weekdays_fixed_while_heatmap_scrolls()
-> Result<(), String> {
    let mut f = statistics_fixture_at(1, (390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    for key in [
        "stats-card-activity",
        "stats-card-forecast",
        "stats-card-cards",
    ] {
        assert_phone_card_edges(&f.rt, key);
    }
    let card = stats_element(&f.rt, "stats-card-activity");
    let expected_scroller = card.rect[2] - 2.0 * 29.0 - 25.56 - 6.0;
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert_close(
        viewport.rect[2],
        expected_scroller,
        "heatmap scroller width",
    );
    assert!(viewport.scroll_axes[0], "heatmap scrolls horizontally");
    let grid = stats_element(&f.rt, "statistics-heatmap-grid");
    assert_close(grid.rect[2], 856.0, "heatmap grid width");
    assert!(
        grid.rect[2] > viewport.rect[2] + STAT_TOLERANCE,
        "heatmap grid is wider than its viewport"
    );
    assert_close(
        grid.rect[0] + grid.rect[2],
        viewport.rect[0] + viewport.rect[2],
        "heatmap grid reaches the right edge",
    );
    let today = stats_element(
        &f.rt,
        &format!("statistics-heatmap-{}", HEATMAP_DAYS - 1),
    );
    assert!(
        today.rect[0] >= viewport.rect[0] - STAT_TOLERANCE
            && today.rect[0] + today.rect[2]
                <= viewport.rect[0] + viewport.rect[2] + STAT_TOLERANCE,
        "today's cell is inside the scroller"
    );
    assert!(
        today.rect[0] > viewport.rect[0],
        "today's cell sits to the right of the scroller's left edge"
    );
    let sunday =
        f.rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("Sun"))
            .expect("weekday label")
            .rect[0];
    f.rt.update(|_, tx| {
        tx.scroll_to_instant("stats-heatmap-scroll", 300.0, 0.0);
    });
    f.rt.frame(0.8);
    let scrolled_grid = stats_element(&f.rt, "statistics-heatmap-grid");
    assert!(
        scrolled_grid.rect[0] > grid.rect[0] + STAT_TOLERANCE,
        "scrolling left moves the grid right"
    );
    f.rt.frame(0.8);
    assert_close(
        stats_element(&f.rt, "statistics-heatmap-grid").rect[0],
        scrolled_grid.rect[0],
        "a user scroll is not snapped back",
    );
    let scrolled_sunday =
        f.rt.elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("Sun"))
            .expect("weekday label after scroll")
            .rect[0];
    assert_eq!(scrolled_sunday, sunday, "weekday labels keep a fixed x");
    for index in 0..168 {
        let cell = stats_element(&f.rt, &format!("statistics-heatmap-{index}"));
        assert_close(cell.rect[2], 28.0, &format!("cell {index} width"));
        assert_close(cell.rect[3], 28.0, &format!("cell {index} height"));
    }
    Ok(())
}

#[test]
fn statistics_desktop_heatmap_does_not_align_or_mark_aligned()
-> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 800.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    let grid = stats_element(&f.rt, "statistics-heatmap-grid");
    assert_close(
        grid.rect[0],
        viewport.rect[0],
        "desktop heatmap keeps its start",
    );
    assert_close(grid.rect[2], 856.0, "desktop heatmap grid width");
    assert!(f.rt.state.statistics.heatmap_aligned_width <= 0.0);

    Ok(())
}

#[test]
fn statistics_resizing_back_to_phone_aligns_again() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    let today = |rt: &Rt| {
        stats_element(rt, &format!("statistics-heatmap-{}", HEATMAP_DAYS - 1))
    };
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(
        today(&f.rt).rect[0] >= viewport.rect[0],
        "phone shows today"
    );

    let state = f.rt.state;
    f.rt = runtime_at(state, (1280.0, 800.0));
    f.rt.settle_all();
    f.rt.frame(0.0);
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    f.rt.settle_all();
    f.rt.frame(0.0);
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(
        today(&f.rt).rect[0] >= viewport.rect[0],
        "narrowing again brings today back"
    );
    Ok(())
}

#[test]
fn statistics_reopening_aligns_to_today_again() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    let today = |rt: &Rt| {
        stats_element(rt, &format!("statistics-heatmap-{}", HEATMAP_DAYS - 1))
    };
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(today(&f.rt).rect[0] >= viewport.rect[0], "first mount");

    f.rt.update(|state, tx| {
        dispatch(state, UiAction::OpenDecks, tx);
    });
    f.rt.frame(0.1);
    f.rt.update(|state, tx| {
        dispatch(state, UiAction::OpenStatistics, tx);
    });
    f.rt.settle_all();
    f.rt.frame(0.0);
    let viewport = stats_element(&f.rt, "stats-heatmap-scroll");
    assert!(
        today(&f.rt).rect[0] >= viewport.rect[0],
        "reopening statistics shows today again"
    );
    Ok(())
}

#[test]
fn statistics_large_totals_are_grouped_in_subtitles() -> Result<(), String> {
    let mut f = statistics_fixture(1)?;
    settle(&mut f.rt);
    f.rt.update(|state, _| {
        let statistics = &mut state.statistics;
        statistics.generation = statistics.generation.wrapping_add(1);
        if let Some(day) = statistics.stats.days.last_mut() {
            day.reviews = 41_148;
        }
    });
    f.rt.frame(0.0);

    let activity = stats_element(&f.rt, "stats-card-activity");
    let activity_texts: Vec<String> = stats_descendants(&f.rt, &activity)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        activity_texts
            .iter()
            .any(|text| text == "168 days, 41,148 reviews, max 41,148/day"),
        "activity subtitle groups thousands, got {activity_texts:?}"
    );

    Ok(())
}

/// Gives the screen a year of history ending today, `reviews` a day.
fn stats_history(rt: &mut Rt, reviews: usize) {
    settle(rt);
    rt.update(|state, _| {
        for (index, day) in state.statistics.stats.days.iter_mut().enumerate() {
            day.day = i64::try_from(index).unwrap_or(0);
            day.reviews = reviews;
            day.ratings = [1, 1, 6, 2];
            day.millis = 4_000;
        }
    });
}

fn trend_bars(rt: &Rt) -> Vec<rune::ElementInfo> {
    stats_elements(rt)
        .into_iter()
        .filter(|element| {
            element.key.as_deref().is_some_and(|key| {
                key.strip_prefix("stats-trend-bar-")
                    .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
            })
        })
        .collect()
}

/// A new range draws its own bars whole, with nothing of the old range fading
/// in over them.
#[test]
fn switching_the_range_lands_the_trend_bars_whole() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 1800.0))?;
    stats_history(&mut f.rt, 5);
    f.rt.frame(0.0);

    for key in [
        "stats-range-quarter",
        "stats-range-all",
        "stats-range-month",
    ] {
        click_key(&mut f.rt, key)?;
        for bar in trend_bars(&f.rt) {
            assert_eq!(
                bar.opacity,
                1.0,
                "{} fades in after {key}",
                bar.key.unwrap_or_default()
            );
        }
    }
    Ok(())
}

#[test]
fn statistics_trends_follow_the_range_picker() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 1800.0))?;
    stats_history(&mut f.rt, 5);
    f.rt.frame(0.0);
    assert_eq!(trend_bars(&f.rt).len(), 30, "a month is a bar a day");

    click_key(&mut f.rt, "stats-range-quarter")?;
    assert_eq!(f.rt.state.statistics.range, Range::Quarter);
    assert_eq!(trend_bars(&f.rt).len(), 13, "a quarter is a bar a week");

    click_key(&mut f.rt, "stats-range-all")?;
    assert_eq!(f.rt.state.statistics.range, Range::All);
    assert!(
        (12..=13).contains(&trend_bars(&f.rt).len()),
        "all time is a bar a month"
    );

    click_key(&mut f.rt, "stats-range-month")?;
    assert_eq!(f.rt.state.statistics.range, Range::Month);
    assert_eq!(trend_bars(&f.rt).len(), 30);
    Ok(())
}

#[test]
fn statistics_trends_stop_at_the_collection_start() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 1800.0))?;
    // The read that fills the trend can still be in flight after one frame.
    settle(&mut f.rt);
    f.rt.frame(0.0);
    assert_eq!(trend_bars(&f.rt).len(), 1, "one day of history, one bar");
    let texts: Vec<String> =
        stats_descendants(&f.rt, &stats_element(&f.rt, "stats-card-trends"))
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    assert!(
        texts.iter().any(|text| text == "1 day, 0 reviews, 0/day"),
        "the subtitle counts the days the collection exists, got {texts:?}"
    );
    Ok(())
}

#[test]
fn statistics_trends_scale_bars_to_the_busiest_day() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 1800.0))?;
    stats_history(&mut f.rt, 10);
    f.rt.update(|state, _| {
        let days = &mut state.statistics.stats.days;
        let last = days.len() - 1;
        if let Some(day) = days.get_mut(last) {
            day.reviews = 40;
        }
        if let Some(day) = days.get_mut(last - 1) {
            day.reviews = 0;
        }
    });
    f.rt.frame(0.0);
    let bars = trend_bars(&f.rt);
    let peak = bars.last().map(|bar| bar.rect[3]).unwrap_or_default();
    let empty = bars
        .get(bars.len().saturating_sub(2))
        .map(|bar| bar.rect[3])
        .unwrap_or_default();
    assert_eq!(peak, 150.0, "the busiest day fills the plot");
    assert_eq!(empty, 5.0, "a quiet day keeps a stub");
    Ok(())
}

#[test]
fn statistics_cards_keep_their_reading_order() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let order: Vec<f32> = [
        "stats-card-activity",
        "stats-card-trends",
        "stats-card-retention",
        "stats-card-answers",
        "stats-card-intervals",
        "stats-card-time",
        "stats-card-forecast",
        "stats-card-cards",
    ]
    .iter()
    .map(|key| stats_element(&f.rt, key).rect[1])
    .collect();
    for pair in order.windows(2) {
        let [above, below] = [pair[0], pair[1]];
        assert!(above + STAT_TOLERANCE < below, "cards keep their order");
    }
    Ok(())
}

#[test]
fn statistics_activity_counts_only_the_days_it_draws() -> Result<(), String> {
    let mut f = statistics_fixture(1)?;
    // A read still in flight would land on top of the fixture below.
    settle(&mut f.rt);
    f.rt.update(|state, _| {
        let days = &mut state.statistics.stats.days;
        if let Some(day) = days.first_mut() {
            day.reviews = 5_000;
        }
        if let Some(day) = days.last_mut() {
            day.reviews = 2;
        }
    });
    f.rt.frame(0.0);

    let activity = stats_element(&f.rt, "stats-card-activity");
    let texts: Vec<String> = stats_descendants(&f.rt, &activity)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        texts
            .iter()
            .any(|text| text == "168 days, 2 reviews, max 2/day"),
        "the heatmap counts its 24 weeks, not the whole year, got {texts:?}"
    );
    Ok(())
}

/// Gives every card a live year of history plus per-range totals it can tell
/// apart: a month holds 100 answers, a quarter 200, a year 300.
fn stats_seeded(rt: &mut Rt) {
    rt.update(|state, _| {
        let statistics = &mut state.statistics;
        for (index, day) in statistics.stats.days.iter_mut().enumerate() {
            day.day = i64::try_from(index).unwrap_or(0);
            day.reviews = 3;
            day.ratings = [0, 0, 2, 1];
            day.millis = 12_000;
        }
        let stats = &mut statistics.stats;
        for (index, (slice, range)) in
            stats.slices.iter_mut().zip(Range::ALL).enumerate()
        {
            let step = u64::try_from(index.saturating_add(1)).unwrap_or(1);
            let scale = usize::try_from(step).unwrap_or(1);
            *slice = Slice {
                reviews: 100_usize.saturating_mul(scale),
                millis: 400_000_u64.saturating_mul(step),
                ratings: [
                    10_usize.saturating_mul(scale),
                    10_usize.saturating_mul(scale),
                    60_usize.saturating_mul(scale),
                    20_usize.saturating_mul(scale),
                ],
                retention: Tally {
                    passed: 8_usize.saturating_add(index).saturating_mul(scale),
                    total: 10_usize.saturating_mul(scale),
                },
                states: [
                    StateAnswers {
                        ratings: [1, 1, 6, 2],
                        retention: Tally::default(),
                    },
                    StateAnswers {
                        ratings: [3, 3, 18, 6],
                        retention: Tally {
                            passed: 25,
                            total: 30,
                        },
                    },
                    StateAnswers {
                        ratings: [6, 6, 36, 12],
                        retention: Tally {
                            passed: 65,
                            total: 70,
                        },
                    },
                ],
                intervals: [1, 2, 3, 4, 0, 0],
                hours: hour_fixture(range),
            };
        }
    });
}

/// A morning-heavy clock, distinct per range so tests can tell them apart.
fn hour_fixture(range: Range) -> [usize; 24] {
    let mut hours = [0_usize; 24];
    let weight = match range {
        Range::Month => 1,
        Range::Quarter => 2,
        Range::All => 3,
    };
    for (hour, count) in hours.iter_mut().enumerate().skip(8).take(10) {
        *count = hour.saturating_sub(7).saturating_mul(weight);
    }
    hours
}

/// Waits for the screen's background read, so a late snapshot cannot land on
/// top of numbers a test wrote.
fn settle(rt: &mut Rt) {
    for _ in 0..40 {
        if !rt.state.statistics.pending {
            return;
        }
        rt.frame(0.05);
    }
    assert!(!rt.state.statistics.pending, "statistics read settles");
}

fn seeded_fixture(viewport: (f32, f32)) -> Result<Fixture, String> {
    let mut f = statistics_fixture_at(1, viewport)?;
    settle(&mut f.rt);
    stats_seeded(&mut f.rt);
    // Bars grow into place, so read their heights once the growth is done.
    f.rt.frame(0.8);
    Ok(f)
}

fn card_texts(rt: &Rt, key: &str) -> Vec<String> {
    stats_descendants(rt, &stats_element(rt, key))
        .into_iter()
        .filter_map(|element| element.text)
        .collect()
}

#[test]
fn statistics_retention_follows_the_range_and_names_the_state_split()
-> Result<(), String> {
    let mut f = seeded_fixture((1280.0, 2000.0))?;
    let texts = card_texts(&f.rt, "stats-card-retention");
    assert!(
        texts.iter().any(|text| text == "1 month"),
        "the card names the window it covers, got {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "80%"),
        "the month reads 8 of 10"
    );
    assert!(texts.iter().any(|text| text == "Young cards"));
    assert!(texts.iter().any(|text| text == "Mature cards"));
    assert!(
        texts.iter().any(|text| text == "30 reviews"),
        "young cards count their own reviews, got {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "70 reviews"),
        "mature cards count their own reviews, got {texts:?}"
    );

    click_key(&mut f.rt, "stats-range-all")?;
    let texts = card_texts(&f.rt, "stats-card-retention");
    assert!(texts.iter().any(|text| text == "All time"));
    assert!(
        texts.iter().any(|text| text == "100%"),
        "all time reads its own window, got {texts:?}"
    );

    for key in [
        "stats-retention-range",
        "stats-retention-young",
        "stats-retention-mature",
    ] {
        let tile = stats_element(&f.rt, key);
        assert_close(tile.radius, 12.0, &format!("{key} radius"));
    }
    Ok(())
}

#[test]
fn statistics_answers_split_the_mix_by_card_state() -> Result<(), String> {
    let f = seeded_fixture((1280.0, 2400.0))?;
    let texts = card_texts(&f.rt, "stats-card-answers");
    assert!(
        texts
            .iter()
            .any(|text| text == "30 days, 100 answers, 90% correct")
    );
    for name in ["New", "Young", "Mature"] {
        assert!(texts.iter().any(|text| text == name), "missing {name} row");
    }
    for index in 0..3 {
        let row = stats_element(&f.rt, &format!("stats-answers-state-{index}"));
        assert!(row.rect[2] > 0.0, "state row {index} is laid out");
        let bar =
            stats_element(&f.rt, &format!("stats-answers-state-{index}-bar"));
        assert_close(bar.rect[3], 12.0, "state row bar height");
    }
    let widths: Vec<f32> = (0..4)
        .filter_map(|index| {
            f.rt.elements()
                .into_iter()
                .find(|element| {
                    element.key.as_deref()
                        == Some(
                            format!("stats-answers-segment-{index}").as_str(),
                        )
                })
                .map(|segment| segment.rect[2])
        })
        .collect();
    assert_eq!(widths.len(), 4, "one segment a rating");
    assert!(widths[2] > widths[3] && widths[3] > widths[0]);
    Ok(())
}

#[test]
fn statistics_answers_round_to_a_hundred_and_line_up() -> Result<(), String> {
    for viewport in [(1280.0, 2400.0), (390.0, 844.0)] {
        check_answers_line_up(viewport)?;
    }
    Ok(())
}

fn check_answers_line_up(viewport: (f32, f32)) -> Result<(), String> {
    let mut f = seeded_fixture(viewport)?;
    f.rt.update(|state, _| {
        let Some(slice) = state.statistics.stats.slices.first_mut() else {
            return;
        };
        slice.ratings = [279, 361, 2_059, 369];
        slice.states = [
            StateAnswers {
                ratings: [23, 24, 169, 27],
                retention: Tally::default(),
            },
            StateAnswers {
                ratings: [87, 115, 670, 111],
                retention: Tally::default(),
            },
            StateAnswers {
                ratings: [169, 222, 1_220, 231],
                retention: Tally::default(),
            },
        ];
    });
    f.rt.frame(0.8);

    let percents: Vec<usize> = (0..4)
        .map(|index| {
            let item =
                stats_element(&f.rt, &format!("stats-answers-legend-{index}"));
            let percent = stats_descendants(&f.rt, &item)
                .into_iter()
                .filter_map(|element| element.text)
                .find(|text| text.ends_with('%'))
                .unwrap_or_default();
            percent.trim_end_matches('%').parse().unwrap_or_default()
        })
        .collect();
    assert_eq!(
        percents
            .iter()
            .copied()
            .fold(0_usize, usize::saturating_add),
        100,
        "rounded shares add up, got {percents:?}"
    );

    let edges: Vec<f32> = (0..3)
        .map(|index| {
            let bar = stats_element(
                &f.rt,
                &format!("stats-answers-state-{index}-bar"),
            );
            bar.rect[0] + bar.rect[2]
        })
        .collect();
    let last = edges.last().copied().unwrap_or_default();
    for edge in &edges {
        assert_close(*edge, last, "every state bar ends on one edge");
    }
    Ok(())
}

#[test]
fn statistics_answers_show_no_share_for_an_empty_window() -> Result<(), String>
{
    let mut f = seeded_fixture((1280.0, 2400.0))?;
    f.rt.update(|state, _| {
        if let Some(slice) = state.statistics.stats.slices.first_mut() {
            *slice = Slice::default();
        }
    });
    f.rt.frame(0.8);

    let percents: Vec<String> = (0..4)
        .map(|index| {
            let item =
                stats_element(&f.rt, &format!("stats-answers-legend-{index}"));
            stats_descendants(&f.rt, &item)
                .into_iter()
                .filter_map(|element| element.text)
                .find(|text| text == "\u{2013}" || text.ends_with('%'))
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(
        percents,
        ["\u{2013}", "\u{2013}", "\u{2013}", "\u{2013}"],
        "an empty window has no share to show"
    );
    Ok(())
}

#[test]
fn statistics_intervals_draw_one_bar_a_bucket() -> Result<(), String> {
    let f = seeded_fixture((1280.0, 2600.0))?;
    for index in 0..6 {
        let bar = stats_element(&f.rt, &format!("stats-interval-bar-{index}"));
        assert!(bar.rect[3] > 0.0, "bucket {index} is drawn");
    }
    let texts = card_texts(&f.rt, "stats-card-intervals");
    assert!(
        texts
            .iter()
            .any(|text| text == "10 reviews, most cards last 1-6m"),
        "the subtitle names the commonest bucket, got {texts:?}"
    );
    let peak = stats_element(&f.rt, "stats-interval-bar-3").rect[3];
    let stub = stats_element(&f.rt, "stats-interval-bar-4").rect[3];
    assert_close(peak, 150.0, "the busiest bucket fills the plot");
    assert_close(stub, 5.0, "an empty bucket keeps a stub");
    Ok(())
}

#[test]
fn statistics_time_draws_the_day_and_the_totals() -> Result<(), String> {
    let mut f = seeded_fixture((1280.0, 2800.0))?;
    let mut drawn = 0;
    for hour in 0..24 {
        let bar = stats_element(&f.rt, &format!("stats-hour-bar-{hour}"));
        if bar.rect[3] > 5.0 {
            drawn += 1;
        }
    }
    assert_eq!(drawn, 10, "the fixture studies from 08 to 17");
    let texts = card_texts(&f.rt, "stats-card-time");
    assert!(
        texts
            .iter()
            .any(|text| text == "30 days, by the hour you reviewed")
    );
    assert!(
        texts.iter().any(|text| text == "6m"),
        "the month's study time, got {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "4s"),
        "400s across 100 cards"
    );
    for key in ["stats-time-total", "stats-time-per-card", "stats-hour-axis"] {
        stats_element(&f.rt, key);
    }

    for (millis, label) in
        [(4_000, "<1m"), (5_400_000, "1h 30m"), (3_600_000, "1h")]
    {
        f.rt.update(|state, _| {
            state.statistics.stats.millis_today = millis;
        });
        f.rt.frame(0.0);
        assert!(
            card_texts(&f.rt, "stats-kpi-time")
                .iter()
                .any(|text| text == label),
            "{millis}ms reads as {label}"
        );
    }
    Ok(())
}

/// Whether an element key names one of the forecast's bars.
fn is_forecast_bar(key: Option<&str>) -> bool {
    key.and_then(|name| name.strip_prefix("stats-forecast-bar-"))
        .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
}

#[test]
fn statistics_forecast_follows_the_range() -> Result<(), String> {
    let mut f = seeded_fixture((1280.0, 3000.0))?;
    f.rt.update(|state, _| {
        let horizon = state.statistics.forecast.len();
        state.statistics.forecast = vec![1; horizon];
    });
    f.rt.frame(0.0);
    let bars = |rt: &Rt| {
        rt.elements()
            .into_iter()
            .filter(|element| !element.exiting)
            .filter(|element| is_forecast_bar(element.key.as_deref()))
            .count()
    };
    assert_eq!(bars(&f.rt), 30, "a month is a bar a day");
    assert!(
        card_texts(&f.rt, "stats-card-forecast")
            .iter()
            .any(|text| text == "next 30 days, 30 cards due"),
        "the month counts a day of dues a bar"
    );

    click_key(&mut f.rt, "stats-range-quarter")?;
    assert_eq!(bars(&f.rt), 13, "a quarter is a bar a week");
    assert!(
        card_texts(&f.rt, "stats-card-forecast")
            .iter()
            .any(|text| text == "next 91 days, 91 cards due")
    );

    click_key(&mut f.rt, "stats-range-all")?;
    assert_eq!(bars(&f.rt), 13, "all time is a bar a month");
    assert!(
        card_texts(&f.rt, "stats-card-forecast")
            .iter()
            .any(|text| text == "next 365 days, 365 cards due"),
        "the whole year of dues is counted"
    );
    Ok(())
}

#[test]
fn statistics_range_drives_every_time_card() -> Result<(), String> {
    let mut f = seeded_fixture((1280.0, 2400.0))?;
    let answers = |rt: &Rt| card_texts(rt, "stats-card-answers");
    assert!(
        answers(&f.rt)
            .iter()
            .any(|text| text == "30 days, 100 answers, 90% correct")
    );

    click_key(&mut f.rt, "stats-range-all")?;
    assert!(
        answers(&f.rt)
            .iter()
            .any(|text| text == "365 days, 300 answers, 90% correct")
    );
    assert!(
        card_texts(&f.rt, "stats-card-time")
            .iter()
            .any(|text| text == "20m"),
        "the year's study time"
    );
    assert_eq!(
        f.rt.elements()
            .into_iter()
            .filter(|element| element
                .key
                .as_deref()
                .is_some_and(|key| { key.starts_with("stats-hour-bar-") }))
            .count(),
        24,
        "a day of hours, whatever the range"
    );
    Ok(())
}

#[test]
fn statistics_phone_stacks_the_new_cards() -> Result<(), String> {
    let mut f = seeded_fixture((390.0, 844.0))?;
    f.rt.settle_all();
    f.rt.frame(0.0);
    for key in [
        "stats-card-trends",
        "stats-card-retention",
        "stats-card-answers",
        "stats-card-intervals",
        "stats-card-time",
        "stats-card-forecast",
    ] {
        assert_phone_card_edges(&f.rt, key);
    }
    let young = stats_element(&f.rt, "stats-retention-young");
    let mature = stats_element(&f.rt, "stats-retention-mature");
    assert!(
        mature.rect[1] > young.rect[1],
        "the state tiles take a row each, so their window fits"
    );
    assert_close(young.rect[0], mature.rect[0], "tiles share a left edge");
    assert_close(young.rect[2], mature.rect[2], "tiles share a width");
    let card = stats_element(&f.rt, "stats-card-retention");
    let padding = young.rect[0] - card.rect[0];
    assert!(
        young.rect[0] + young.rect[2]
            <= card.rect[0] + card.rect[2] - padding + STAT_TOLERANCE,
        "the state tiles stay inside the card's padding"
    );
    assert!(
        stats_element(&f.rt, "stats-hour-bar-23").rect[0] + 20.0 < 390.0,
        "the hour histogram stays inside the card"
    );
    Ok(())
}

#[test]
fn statistics_explain_their_numbers_on_hover() -> Result<(), String> {
    let mut f = seeded_fixture((1280.0, 2600.0))?;
    for (key, wanted) in [
        ("stats-tile-new", "Cards you have not answered yet."),
        (
            "stats-tile-learning",
            "Cards still in their learning steps, back within minutes.",
        ),
        (
            "stats-tile-review",
            "Cards that graduated, back in days or months.",
        ),
        ("stats-tile-total", "Every card in the collection."),
        (
            "stats-retention-young",
            "Answers on cards with intervals of 20 days or less.",
        ),
        (
            "stats-retention-mature",
            "Answers on cards with intervals over 20 days.",
        ),
        (
            "stats-retention-range",
            "Only the reviews of the last month count.",
        ),
        (
            "stats-kpi-streak",
            "Days in a row with at least one review.",
        ),
        (
            "stats-answers-legend-0",
            "Forgot the card. It comes back in its relearning step.",
        ),
        (
            "stats-answers-state-2",
            "Answers on cards with intervals over 20 days.",
        ),
        (
            "stats-time-per-card",
            "How long one answer took on average.",
        ),
    ] {
        let element = stats_element(&f.rt, key);
        assert_eq!(
            element.help.as_deref(),
            Some(wanted),
            "the {key} tile explains itself"
        );
    }

    let axis = stats_element(&f.rt, "stats-interval-axis");
    let helps: Vec<String> = stats_descendants(&f.rt, &axis)
        .into_iter()
        .filter_map(|element| element.help)
        .collect();
    let wanted = "Reviews that left the card due in 2 to 7 days.";
    assert!(
        helps.iter().any(|help| help == wanted),
        "the bucket labels say what they count, got {helps:?}"
    );

    let mature = stats_element(&f.rt, "stats-retention-mature");
    f.rt.pointer_move(
        mature.rect[0] + mature.rect[2] * 0.5,
        mature.rect[1] + mature.rect[3] * 0.5,
    );
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    let (tip, _) =
        f.rt.help_tooltip()
            .ok_or("the resting tile showed no tooltip")?;
    assert!(
        tip.contains("over 20 days"),
        "the mature tile says where young ends: {tip:?}"
    );
    Ok(())
}

/// A plot draws no numbers, so each bar and each heatmap day reads out the
/// value it holds under the pointer.
#[test]
fn a_bar_and_a_heatmap_day_read_out_their_values() -> Result<(), String> {
    let mut f = seeded_fixture((1280.0, 3000.0))?;

    let bar = stats_element(&f.rt, "stats-trend-bar-1");
    let name = bar
        .label
        .clone()
        .ok_or("the bar names its bucket and count")?;
    assert!(name.contains("reviews"), "the bar reads out: {name:?}");
    f.rt.pointer_move(
        bar.rect[0] + bar.rect[2] * 0.5,
        bar.rect[1] + bar.rect[3] * 0.5,
    );
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    let (tip, _) =
        f.rt.help_tooltip()
            .ok_or("the resting bar showed no tooltip")?;
    assert_eq!(tip, name, "the bar's tooltip repeats its name");

    let day = (0..HEATMAP_DAYS)
        .map(|index| {
            stats_element(&f.rt, &format!("statistics-heatmap-{index}"))
        })
        .find(|cell| cell.help.is_some())
        .ok_or("no heatmap day holds a review")?;
    let name = day.label.clone().ok_or("the day names itself")?;
    assert!(name.contains("reviews"), "the day reads out: {name:?}");
    f.rt.pointer_move(
        day.rect[0] + day.rect[2] * 0.5,
        day.rect[1] + day.rect[3] * 0.5,
    );
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    let (tip, _) =
        f.rt.help_tooltip()
            .ok_or("the resting day showed no tooltip")?;
    assert_eq!(tip, name, "the day's tooltip repeats its name");
    let hovered =
        f.rt.state
            .statistics
            .hover
            .ok_or("the resting day did not reach the metrics")?;
    let entry =
        f.rt.state
            .statistics
            .stats
            .days
            .iter()
            .find(|day| day.day == hovered)
            .ok_or("the metrics know the day under the pointer")?;
    let wanted = entry.accuracy_percent().map_or_else(
        || String::from("\u{2013}"),
        |percent| format!("{percent}%"),
    );
    let shown =
        stats_descendants(&f.rt, &stats_element(&f.rt, "stats-kpi-accuracy"))
            .into_iter()
            .filter_map(|element| element.text)
            .find(|text| text.ends_with('%') || text == "\u{2013}")
            .ok_or("the accuracy metric shows a share")?;
    assert_eq!(shown, wanted, "the metrics read the day under the pointer");

    f.rt.pointer_move(4.0, 4.0);
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        f.rt.state.statistics.hover, None,
        "the metrics let the day go when the pointer leaves"
    );
    Ok(())
}

#[test]
fn statistics_charts_leave_out_the_peak_labels_and_dates() -> Result<(), String>
{
    let f = seeded_fixture((1280.0, 3000.0))?;
    for key in [
        "stats-card-trends",
        "stats-card-intervals",
        "stats-card-time",
        "stats-card-forecast",
    ] {
        let texts = card_texts(&f.rt, key);
        assert!(
            !texts.iter().any(|text| text.starts_with("max ")),
            "{key} names no ceiling, got {texts:?}"
        );
    }
    for key in ["stats-trend-axis", "stats-forecast-axis"] {
        assert!(
            stats_elements(&f.rt)
                .into_iter()
                .all(|element| element.key.as_deref() != Some(key)),
            "{key} is gone"
        );
    }
    let plot = stats_element(&f.rt, "stats-forecast-bars");
    let labels: Vec<String> = stats_descendants(&f.rt, &plot)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        labels.is_empty(),
        "the forecast leaves its bars unlabelled, got {labels:?}"
    );
    let retention = card_texts(&f.rt, "stats-card-retention");
    assert!(
        !retention
            .iter()
            .any(|text| text == "Learning steps are not counted as reviews"),
        "the retention card keeps no note, got {retention:?}"
    );
    Ok(())
}

#[test]
fn statistics_scroll_keeps_room_below_the_last_card() -> Result<(), String> {
    let mut f = statistics_fixture_at(1, (1280.0, 800.0))?;
    settle(&mut f.rt);
    f.rt.update(|_, tx| {
        tx.scroll_to_instant("statistics-scroll", 0.0, 10_000.0);
    });
    f.rt.frame(0.8);
    let viewport = stats_element(&f.rt, "statistics-scroll");
    let card = stats_element(&f.rt, "stats-card-cards");
    let gap =
        viewport.rect[1] + viewport.rect[3] - (card.rect[1] + card.rect[3]);
    assert!(
        gap >= 32.0,
        "the last card ends {gap} above the scroll bottom"
    );
    Ok(())
}
