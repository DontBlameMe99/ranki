//! Statistics screen: totals, heatmap, forecast and the responsive
//! layout.

use super::{Fixture, Rt, no_save, press, runtime_at, seed};
use crate::app::{UiAction, View, dispatch};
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
        assert_close(cell.radius, 7.0, &format!("cell {index} radius"));
        rects.push(cell.rect);
    }
    for (index, current) in rects.iter().enumerate() {
        let below = index + 1;
        if below < rects.len() && below % 7 != 0 {
            assert_close(
                rects[below][1] - (current[1] + current[3]),
                6.0,
                &format!("cell {index} vertical gap"),
            );
        }
        let right = index + 7;
        if right < rects.len() {
            assert_close(
                rects[right][0] - (current[0] + current[2]),
                6.0,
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
fn statistics_forecast_matches_the_spec_geometry() -> Result<(), String> {
    let f = statistics_fixture(1)?;
    let bars = stats_element(&f.rt, "stats-forecast-bars");
    assert_close(bars.rect[3], 240.0, "forecast bars height");
    for index in 0..14 {
        let bar = stats_element(&f.rt, &format!("stats-forecast-bar-{index}"));
        assert_close(bar.radius, 8.0, &format!("forecast bar {index} radius"));
        assert!(
            bar.rect[2] <= 56.0 + STAT_TOLERANCE,
            "forecast bar {index} width {} exceeds 56",
            bar.rect[2]
        );
    }
    let divider = stats_element(&f.rt, "stats-forecast-divider");
    assert_close(divider.rect[2], 1.0, "forecast divider width");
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
        assert_close(tile.radius, 14.0, &format!("{key} radius"));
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

#[expect(
    clippy::too_many_lines,
    reason = "the phone heatmap test checks geometry, alignment, and scrolling"
)]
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
        let card = stats_element(&f.rt, key);
        assert_close(card.rect[0], 16.0, &format!("{key} x"));
        assert_close(card.rect[2], 358.0, &format!("{key} width"));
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
    assert_close(grid.rect[2], 810.0, "heatmap grid width");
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
    let bars = stats_element(&f.rt, "stats-forecast-bars");
    let labels: Vec<String> = stats_descendants(&f.rt, &bars)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    for day in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] {
        assert!(
            !labels.iter().any(|label| label == day),
            "compact forecast omits the {day} label"
        );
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
    assert_close(grid.rect[2], 810.0, "desktop heatmap grid width");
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
fn statistics_phone_forecast_divider_has_even_gaps() -> Result<(), String> {
    let f = statistics_fixture_at(1, (390.0, 844.0))?;
    let divider = stats_element(&f.rt, "stats-forecast-divider");
    let before = stats_element(&f.rt, "stats-forecast-bar-6");
    let after = stats_element(&f.rt, "stats-forecast-bar-7");
    assert_close(
        divider.rect[0] - (before.rect[0] + before.rect[2]),
        12.0,
        "gap before divider",
    );
    assert_close(
        after.rect[0] - (divider.rect[0] + divider.rect[2]),
        12.0,
        "gap after divider",
    );
    Ok(())
}

#[test]
fn statistics_mid_width_uses_desktop_padding_and_forecast_spacing()
-> Result<(), String> {
    let f = statistics_fixture_at(1, (1200.0, 800.0))?;
    for key in [
        "stats-card-activity",
        "stats-card-forecast",
        "stats-card-cards",
    ] {
        let card = stats_element(&f.rt, key);
        assert_close(card.rect[0], 264.0, &format!("{key} x"));
        assert_close(card.rect[2], 904.0, &format!("{key} width"));
    }
    let bars = stats_element(&f.rt, "stats-forecast-bars");
    for index in [0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12] {
        let current =
            stats_element(&f.rt, &format!("stats-forecast-bar-{index}"));
        let next =
            stats_element(&f.rt, &format!("stats-forecast-bar-{}", index + 1));
        assert_close(
            next.rect[0] - (current.rect[0] + current.rect[2]),
            10.0,
            &format!("forecast gap {index}"),
        );
    }
    let sizes: Vec<f32> = stats_descendants(&f.rt, &bars)
        .into_iter()
        .filter_map(|element| element.text_style.map(|style| style.size))
        .collect();
    assert!(
        sizes.len() >= 28,
        "forecast bars label their values and days"
    );
    assert!(
        sizes
            .iter()
            .all(|size| (size - 13.0).abs() <= STAT_TOLERANCE),
        "forecast text uses the desktop size, got {sizes:?}"
    );
    Ok(())
}

#[test]
fn statistics_large_totals_are_grouped_in_subtitles() -> Result<(), String> {
    let mut f = statistics_fixture(1)?;
    for _ in 0..40 {
        if !f.rt.state.statistics.pending {
            break;
        }
        f.rt.frame(0.05);
    }
    assert!(!f.rt.state.statistics.pending, "statistics read settles");
    f.rt.update(|state, _| {
        let statistics = &mut state.statistics;
        statistics.generation = statistics.generation.wrapping_add(1);
        statistics.stats.total_reviews = 41_148;
        statistics.stats.days[0].reviews = 41_148;
    });
    f.rt.frame(0.0);

    let forecast = stats_element(&f.rt, "stats-card-forecast");
    let forecast_texts: Vec<String> = stats_descendants(&f.rt, &forecast)
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    assert!(
        forecast_texts
            .iter()
            .any(|text| text == "41,148 reviews, 0s studied"),
        "forecast subtitle groups thousands, got {forecast_texts:?}"
    );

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
