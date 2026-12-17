use crate::components::Tip;
use rune::{El, col, el, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Bordered, Palette, Rounding},
};

use super::aggregate::{HOURS, Slice, Trend};
use super::chart::{Bar, PLOT_HEIGHT, bar_hue, gap_for, plot};
use super::{StatCard, State, card, duration_label, grouped, label};
use crate::theme::Pad;
use crate::theme::Space;

const HOUR_TICKS: [&str; 5] = ["00", "06", "12", "18", "23"];
const TILE_MIN_WIDTH: f32 = 150.0;

impl State {
    pub(super) fn time_of_day(
        state: &AppState,
        trend: &Trend,
        slice: &Slice,
    ) -> El {
        let colors = state.colors();
        let gap = gap_for(HOURS);
        let peak = slice.hours.iter().copied().max().unwrap_or_default();
        let mut bars = plot("stats-hour-bars", gap, PLOT_HEIGHT);
        let mut shown: Option<String> = None;
        for hour in 0..HOURS {
            let count = slice.hours.get(hour).copied().unwrap_or(0);
            let key = format!("stats-hour-bar-{hour}");
            let label = format!("{hour:02}:00, {} reviews", grouped(count));
            let picked =
                state.statistics.selected_bar.as_deref() == Some(key.as_str());
            shown = picked.then(|| label.clone()).or(shown);
            bars = bars.child(
                Bar {
                    key,
                    value: count,
                    peak,
                    hue: bar_hue(count, colors.surface0, colors.blue),
                    label,
                    selected: picked,
                    ink: colors.text,
                }
                .build(),
            );
        }
        card(
            colors,
            StatCard {
                key: "stats-card-time",
                title: "Time of day",
                subtitle: Some(shown.unwrap_or_else(|| {
                    format!(
                        "{}, by the hour you reviewed",
                        theme::counted(trend.days, "day")
                    )
                })),
                side: None,
            },
        )
        .child(
            col()
                .w_full()
                .gap_by(Space::GROUP)
                .child(bars)
                .child(hour_axis(colors))
                .child(tiles(colors, slice)),
        )
    }
}

fn tiles(colors: Palette, slice: &Slice) -> El {
    let per_card = slice
        .seconds_per_card()
        .map_or_else(|| String::from("\u{2013}"), |secs| format!("{secs}s"));
    let mut grid = el()
        .w_full()
        .auto_fit_columns(TILE_MIN_WIDTH)
        .gap_by(Space::RELATED);
    for (key, name, value, help) in [
        (
            "stats-time-total",
            "Time studied",
            duration_label(slice.millis),
            "Time spent answering cards in the window.",
        ),
        (
            "stats-time-per-card",
            "Seconds per card",
            per_card,
            "How long one answer took on average.",
        ),
    ] {
        grid = grid.child(
            col()
                .key(key)
                .pad_x(Space::units(5))
                .pad_y(Space::BLOCK)
                .rounded(Rounding::Control)
                .fill(colors.mantle)
                .tip(help)
                .child(label(name, 13.0, colors.subtext))
                .child(
                    text(value)
                        .font(theme::text_style(22.0, 700.0))
                        .color(colors.text)
                        .margin_t(Space::GROUP),
                ),
        );
    }
    grid
}

fn hour_axis(colors: Palette) -> El {
    let mut ticks = row()
        .key("stats-hour-axis")
        .w_full()
        .h(16.0)
        .justify_between();
    for tick in HOUR_TICKS {
        ticks = ticks.child(label(tick, 11.0, colors.subtext).max_lines(1));
    }
    ticks.tip("Hour of the day, from midnight.")
}
