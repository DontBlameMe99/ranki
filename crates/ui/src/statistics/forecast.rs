use rune::El;

use crate::{
    app::State as AppState,
    theme::{self, Palette},
};

use super::aggregate::{DueBar, due_bars, short_date};
use super::chart::{Bar, PLOT_HEIGHT, SplitBar, gap_for, plot};
use super::{StatCard, State, card, grouped};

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
        let mut shown: Option<String> = None;
        for (index, due) in bars.iter().enumerate() {
            let done = done_for(index, self.forecast_done_today);
            let label = forecast_label(self, due, done);
            let key = format!("stats-forecast-bar-{index}");
            let picked = self.selected_bar.as_deref() == Some(key.as_str());
            shown = picked.then(|| label.clone()).or(shown);
            plot_row = plot_row.child(
                ForecastBar {
                    key,
                    due,
                    index,
                    done,
                    peak,
                    colors,
                    label,
                    picked,
                }
                .build(),
            );
        }
        card(
            colors,
            StatCard {
                key: "stats-card-forecast",
                title: "Forecast",
                subtitle: Some(shown.unwrap_or_else(|| {
                    format!(
                        "next {}, {} cards due",
                        theme::counted(horizon, "day"),
                        grouped(total)
                    )
                })),
                side: None,
            },
        )
        .child(plot_row)
    }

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
fn forecast_label(state: &State, due: &DueBar, done: usize) -> String {
    if done == 0 {
        format!("{}, {} due", state.bar_span(due), grouped(due.due))
    } else {
        format!(
            "{}, {} due, {} done today",
            state.bar_span(due),
            grouped(due.due),
            grouped(done)
        )
    }
}

const fn due_hue(due: &DueBar, index: usize, colors: Palette) -> rune::Color {
    if due.is_day() && index == 0 {
        colors.peach
    } else {
        colors.mauve
    }
}

const fn done_for(index: usize, done_today: usize) -> usize {
    if index == 0 { done_today } else { 0 }
}

const fn shown(due: &DueBar, index: usize, done_today: usize) -> usize {
    due.due.saturating_add(done_for(index, done_today))
}

struct ForecastBar<'a> {
    key: String,
    due: &'a DueBar,
    index: usize,
    done: usize,
    peak: usize,
    colors: Palette,
    label: String,
    picked: bool,
}

impl ForecastBar<'_> {
    fn build(self) -> El {
        let hue = due_hue(self.due, self.index, self.colors);
        if self.done == 0 {
            Bar {
                key: self.key,
                value: self.due.due,
                peak: self.peak,
                hue,
                label: self.label,
                selected: self.picked,
                ink: self.colors.text,
            }
            .build()
        } else {
            SplitBar {
                key: self.key,
                due: self.due.due,
                done: self.done,
                peak: self.peak,
                hue,
                done_hue: self.colors.green,
                label: self.label,
                selected: self.picked,
                ink: self.colors.text,
            }
            .build()
        }
    }
}
