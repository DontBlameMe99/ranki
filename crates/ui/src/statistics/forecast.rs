//! Forecast card: the cards coming due over the chosen range.

use rune::El;

use crate::{
    app::State as AppState,
    theme::{self, Palette},
};

use super::aggregate::{DueBar, due_bars, short_date};
use super::chart::{PLOT_HEIGHT, bar, gap_for, plot};
use super::{State, card, grouped};

impl State {
    pub(super) fn forecast(&self, state: &AppState) -> El {
        let colors = state.colors();
        let today = self.stats.days.last().map_or(0, |day| day.day);
        let horizon = self.range.window(self.forecast.len());
        let bars = due_bars(&self.forecast, today, horizon);
        let total = bars
            .iter()
            .fold(0_usize, |sum, bar| sum.saturating_add(bar.due));
        let peak = bars.iter().map(|bar| bar.due).max().unwrap_or_default();
        let mut plot_row =
            plot("stats-forecast-bars", gap_for(bars.len()), PLOT_HEIGHT);
        for (index, due) in bars.iter().enumerate() {
            plot_row = plot_row.child(bar(
                format!("stats-forecast-bar-{index}"),
                due.due,
                peak,
                due_hue(due, index, colors),
                format!("{}, {} due", self.bar_span(due), grouped(due.due)),
            ));
        }
        card(
            colors,
            "stats-card-forecast",
            "Forecast",
            Some(format!(
                "next {}, {} cards due",
                theme::counted(horizon, "day"),
                grouped(total)
            )),
            None,
        )
        .child(plot_row)
    }

    /// The days one bar covers, for its accessible name.
    fn bar_span(&self, due: &DueBar) -> String {
        if due.is_day() {
            return short_date(due.first_day, self.collection_start);
        }
        format!(
            "{} to {}",
            short_date(due.first_day, self.collection_start),
            short_date(due.last_day, self.collection_start)
        )
    }
}

/// The bar's colour: today stands out from the rest of the horizon.
const fn due_hue(due: &DueBar, index: usize, colors: Palette) -> rune::Color {
    if due.is_day() && index == 0 {
        colors.peach
    } else {
        colors.mauve
    }
}
