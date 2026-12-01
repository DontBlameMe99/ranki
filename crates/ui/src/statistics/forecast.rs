//! Forecast card: the cards coming due, over a week, a month, or a quarter.

use rune::{Anim, Color, Cursor, El, Tx, col, el, row, text};

use crate::{
    app::{State as AppState, UiAction, dispatch},
    theme::{self, Palette},
};

use super::aggregate::{
    DueBar, HORIZONS, due_bars, forecast_step, short_date, weekday,
};
use super::chart::{
    LABEL_ROOM, NAMED_PLOT_HEIGHT, PLOT_HEIGHT, axis_cell, axis_ends, axis_row,
    bar, geometry, peak_label, plot, tall_bar,
};
use super::{CARD_PADDING_X, State, card, days_copy, grouped};

/// Horizon the card opens on.
pub(super) const DEFAULT_HORIZON: usize = HORIZONS[0];
/// Bar width below which a count is shortened, so it cannot collide.
const COUNT_ROOM: f32 = 56.0;

/// How the bars of the current horizon name themselves.
#[derive(Clone, Copy)]
enum Naming {
    /// A week names each bar with its count and its weekday.
    Week { compact: bool },
    /// Longer horizons leave the naming to the axis.
    Dates,
}

impl State {
    pub(super) fn forecast(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let today = self.stats.days.last().map_or(0, |day| day.day);
        let bars = due_bars(&self.forecast, today, self.horizon);
        let total = bars
            .iter()
            .fold(0_usize, |sum, bar| sum.saturating_add(bar.due));
        let peak = bars.iter().map(|bar| bar.due).max().unwrap_or_default();
        let (gap, bar_width) =
            geometry(width - 2.0 * CARD_PADDING_X, bars.len());
        // A week fits its count above every bar and its weekday below.
        let naming = if bars.len() <= HORIZONS[0] {
            Naming::Week {
                compact: bar_width < COUNT_ROOM,
            }
        } else {
            Naming::Dates
        };
        let height = if matches!(naming, Naming::Week { .. }) {
            NAMED_PLOT_HEIGHT
        } else {
            PLOT_HEIGHT
        };
        let mut plot_row = plot("stats-forecast-bars", gap, height);
        for (index, due) in bars.iter().enumerate() {
            plot_row =
                plot_row.child(self.due_bar(due, index, peak, naming, colors));
        }
        card(
            colors,
            "stats-card-forecast",
            "Forecast",
            Some(format!(
                "next {}, {} cards due",
                days_copy(self.horizon),
                grouped(total)
            )),
            Some(horizon_picker(state, colors)),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(peak_label(
                    format!(
                        "max {}/{}",
                        grouped(peak),
                        if forecast_step(self.horizon) == 1 {
                            "day"
                        } else {
                            "week"
                        }
                    ),
                    colors,
                ))
                .child(plot_row)
                .child(self.axis(colors, &bars, gap, bar_width >= LABEL_ROOM)),
        )
    }

    /// One bar: a week names its weekday, longer horizons only its date.
    #[expect(
        clippy::too_many_arguments,
        reason = "a forecast bar carries its day, ceiling, naming, and ink"
    )]
    fn due_bar(
        &self,
        due: &DueBar,
        index: usize,
        peak: usize,
        naming: Naming,
        colors: Palette,
    ) -> El {
        let key = format!("stats-forecast-bar-{index}");
        let hue = due_hue(due, index, colors);
        if let Naming::Week { compact } = naming {
            return tall_bar(
                key,
                due.due,
                peak,
                hue,
                &counted(due.due, compact),
                weekday(due.first_day, self.collection_start),
                colors,
            );
        }
        bar(
            key,
            due.due,
            peak,
            hue,
            format!("{}, {} due", self.bar_span(due), grouped(due.due)),
        )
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

    /// Dates under the bars: one per bar, or the two ends when they fit.
    #[expect(
        clippy::too_many_arguments,
        reason = "an axis needs the bars it labels, their gaps, and its ink"
    )]
    fn axis(
        &self,
        colors: Palette,
        bars: &[DueBar],
        gap: f32,
        labelled: bool,
    ) -> El {
        let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
            return axis_row("stats-forecast-axis", gap);
        };
        if bars.len() <= HORIZONS[0] {
            return axis_row("stats-forecast-axis", gap);
        }
        if !labelled {
            return axis_ends(
                "stats-forecast-axis",
                short_date(first.first_day, self.collection_start),
                short_date(last.last_day, self.collection_start),
                colors,
            );
        }
        let mut dates = axis_row("stats-forecast-axis", gap);
        for due in bars {
            dates = dates.child(axis_cell(
                short_date(due.first_day, self.collection_start),
                colors,
            ));
        }
        dates
    }
}

/// A count that fits above a narrow bar: `1.2k`, `12.3k`, `123k`.
fn counted(value: usize, compact: bool) -> String {
    if !compact || value < 1_000 {
        return grouped(value);
    }
    let tenths = value.saturating_add(50).div_euclid(100);
    let whole = tenths.div_euclid(10);
    let tenth = tenths.rem_euclid(10);
    if whole < 100 {
        format!("{whole}.{tenth}k")
    } else {
        format!("{whole}k")
    }
}

/// The bar's colour: today stands out from the rest of the horizon.
const fn due_hue(due: &DueBar, index: usize, colors: Palette) -> Color {
    if due.is_day() && index == 0 {
        colors.peach
    } else {
        colors.mauve
    }
}

fn horizon_picker(state: &AppState, colors: Palette) -> El {
    let mut pills = row()
        .gap(2.0)
        .padding(3.0)
        .radius(12.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .border_layout();
    for horizon in HORIZONS {
        let picked = state.statistics.horizon == horizon;
        pills = pills.child(
            row()
                .key(format!("stats-horizon-{horizon}"))
                .role("button")
                .checked(picked)
                .focusable(true)
                .label(days_copy(horizon))
                .h(28.0)
                .px(12.0)
                .radius(9.0)
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover_group_pointer()
                .hover_motion(Anim::INSTANT, Anim::INSTANT)
                .fill(if picked {
                    colors.mauve
                } else {
                    Color::TRANSPARENT
                })
                .focus_ring(2.0, 2.0, colors.mauve)
                .on_press_tx(move |app: &mut AppState, tx: &mut Tx| {
                    dispatch(app, UiAction::SetStatsHorizon(horizon), tx);
                })
                .child(
                    text(days_copy(horizon))
                        .font(theme::text_style(
                            13.0,
                            if picked { 600.0 } else { 500.0 },
                        ))
                        .color(if picked {
                            colors.crust
                        } else {
                            colors.subtext
                        }),
                ),
        );
    }
    el().key("stats-horizon")
        .role("group")
        .label("Forecast horizon")
        .focus_group()
        .child(pills)
}
