//! Forecast card: the cards coming due over the chosen range.

use rune::El;

use crate::{
    app::State as AppState,
    theme::{self, Palette},
};

use super::aggregate::{DueBar, due_bars, short_date};
use super::chart::{PLOT_HEIGHT, bar, bar_split, gap_for, plot};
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
        let peak = bars
            .iter()
            .enumerate()
            .map(|(index, bar)| shown(bar, index, self.forecast_done_today))
            .max()
            .unwrap_or_default();
        let mut plot_row =
            plot("stats-forecast-bars", gap_for(bars.len()), PLOT_HEIGHT);
        for (index, due) in bars.iter().enumerate() {
            let done = done_for(index, self.forecast_done_today);
            plot_row =
                plot_row.child(self.bar_for(due, index, done, peak, colors));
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

    #[expect(
        clippy::too_many_arguments,
        reason = "one bar needs its day, done count, ceiling, and palette"
    )]
    fn bar_for(
        &self,
        due: &DueBar,
        index: usize,
        done: usize,
        peak: usize,
        colors: Palette,
    ) -> El {
        let key = format!("stats-forecast-bar-{index}");
        let hue = due_hue(due, index, colors);
        if done == 0 {
            let label =
                format!("{}, {} due", self.bar_span(due), grouped(due.due));
            bar(key, due.due, peak, hue, label)
        } else {
            let label = format!(
                "{}, {} due, {} done today",
                self.bar_span(due),
                grouped(due.due),
                grouped(done)
            );
            bar_split(key, due.due, done, peak, hue, colors.green, label)
        }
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

/// The done count one bar carries: only today's bar carries it.
const fn done_for(index: usize, done_today: usize) -> usize {
    if index == 0 { done_today } else { 0 }
}

/// The count today's bar shows: what is still due plus what is already done.
const fn shown(due: &DueBar, index: usize, done_today: usize) -> usize {
    due.due.saturating_add(done_for(index, done_today))
}
