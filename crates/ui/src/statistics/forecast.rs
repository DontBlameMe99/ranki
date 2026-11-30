//! Forecast card: the seven studied days and the seven days due next.

use rune::{El, col, el, row, text};

use crate::app::State as AppState;
use crate::theme::{self, Palette};

use super::aggregate::{DAYS, ForecastDay, forecast_days, weekday};
use super::{
    CARD_PADDING_X, State, card, dot_label, duration_label, grouped, label,
};

const FORECAST_HEIGHT: f32 = 240.0;
const FORECAST_PEAK_HEIGHT: f32 = 170.0;
const FORECAST_MIN_BAR_HEIGHT: f32 = 6.0;
const FORECAST_BAR_WIDTH: f32 = 56.0;
const FORECAST_DIVIDER_WIDTH: f32 = 1.0;
const FORECAST_DIVIDER_MARGIN: f32 = 8.0;
const FORECAST_HEADER_FIT: f32 = 532.0;

impl State {
    #[expect(
        clippy::excessive_nesting,
        reason = "the chart needs one conditional divider between two groups"
    )]
    pub(super) fn forecast(&self, state: &AppState, width: f32) -> El {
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
            "{} reviews, {} studied",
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

#[cfg(test)]
mod tests {
    use super::compact_forecast_value;

    #[test]
    fn compact_forecast_labels_stay_short() {
        assert_eq!(compact_forecast_value(5_555), "6k");
        assert_eq!(compact_forecast_value(999_499), "999k");
        assert_eq!(compact_forecast_value(999_999), "1m");
    }
}
