//! Review activity card: the day heatmap, its legend, and the hover metrics.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use rune::{El, Tx, col, el, row, text};

use crate::{
    app::{State as AppState, UiAction, dispatch},
    components::{self, Tone, pointer},
    icons,
    theme::{self, Bordered, Palette, Rounding, Style, alpha},
};

use super::aggregate::{
    DAYS, DayReviews, HEATMAP_DAYS, HEATMAP_WEEKS, WEEKDAYS, day_date,
    heatmap_start, month_name,
};
use super::{
    CARD_PADDING_X, State, card, duration_label, grouped, label, strong,
};

const HEATMAP_CELL: f32 = 28.0;
const HEATMAP_GAP: Space = Space::GROUP;
const HEATMAP_GRID_WIDTH: f32 = 856.0;
const HEATMAP_LABEL_WIDTH: f32 = 25.56;
const KPI_MIN_WIDTH: f32 = 170.0;
const HEATMAP_SIDE_GAP: Space = Space::units(12);
const HEATMAP_VIEWPORT_MAX: f32 =
    HEATMAP_LABEL_WIDTH + 10.0 + HEATMAP_GRID_WIDTH;
const ACTIVITY_HEADER_FIT: f32 = 440.0;

impl State {
    pub(super) fn activity(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let window = self
            .stats
            .days
            .get(self.stats.days.len().saturating_sub(HEATMAP_DAYS)..)
            .unwrap_or_default();
        let peak = window.iter().map(|day| day.reviews).max().unwrap_or(0);
        let total = window
            .iter()
            .fold(0_usize, |sum, day| sum.saturating_add(day.reviews));
        let panel = card(
            colors,
            "stats-card-activity",
            "Review activity",
            Some(activity_summary(HEATMAP_DAYS, total, peak)),
            Some(if width - 2.0 * CARD_PADDING_X.px() < ACTIVITY_HEADER_FIT {
                activity_legend(colors)
            } else {
                activity_legend(colors).margin_t(Space::INLINE)
            }),
        );
        if let Some(error) = &self.error {
            return panel.child(error_state(state, error));
        }
        // The KPI column sits beside the grid only when both fit, and only
        // then does the grid owe it a gutter.
        let inner = width - 2.0 * CARD_PADDING_X.px();
        let viewport = inner.min(HEATMAP_VIEWPORT_MAX);
        let beside = viewport + HEATMAP_SIDE_GAP.px() + KPI_MIN_WIDTH <= inner;
        panel.child(
            row()
                .w_full()
                .flex_wrap()
                .items_start()
                .child(self.heatmap(colors, peak, width, beside))
                .child(self.kpi(colors)),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the heatmap needs its own viewport width"
    )]
    fn heatmap(
        &self,
        colors: Palette,
        peak: usize,
        width: f32,
        beside: bool,
    ) -> El {
        let mut weekdays = col()
            .gap_by(HEATMAP_GAP)
            .w(HEATMAP_LABEL_WIDTH)
            .margin_t(Space::SECTION);
        for name in WEEKDAYS {
            weekdays = weekdays.child(
                row().h(HEATMAP_CELL).items_center().child(label(
                    name,
                    12.0,
                    colors.subtext,
                )),
            );
        }
        let oldest = self.stats.days.first().map_or(0, |day| day.day);
        let today = self.stats.days.last().map_or(0, |day| day.day);
        let this_sunday = heatmap_start(today, self.collection_start);
        let start = this_sunday.saturating_sub(
            i64::try_from((HEATMAP_WEEKS - 1) * DAYS).unwrap_or(0),
        );
        let mut months = row()
            .w(HEATMAP_GRID_WIDTH)
            .h(16.0)
            .gap_by(HEATMAP_GAP)
            .margin_b(HEATMAP_GAP)
            .equal_columns(HEATMAP_WEEKS);
        for week in 0..HEATMAP_WEEKS {
            let week_start = start.saturating_add(
                i64::try_from(week.saturating_mul(DAYS)).unwrap_or(0),
            );
            let name = month_cell(
                week,
                week_start,
                HEATMAP_CELL,
                self.collection_start,
            );
            months =
                months.child(label(name, 12.0, colors.subtext).grid_cell(week));
        }
        let mut grid = row()
            .w(HEATMAP_GRID_WIDTH)
            .gap_by(HEATMAP_GAP)
            .equal_columns(HEATMAP_WEEKS)
            .key("statistics-heatmap-grid");
        for week in 0..HEATMAP_WEEKS {
            grid = grid.child(
                self.heatmap_column(colors, start, oldest, today, peak, week),
            );
        }
        let inner = width - 2.0 * CARD_PADDING_X.px();
        // The whole 24-week grid is the primary content: give it every point
        // it needs (today sits in the last week) and let the KPI wrap below
        // when it no longer fits beside it.
        let viewport = inner.min(HEATMAP_VIEWPORT_MAX);
        let scroller =
            (viewport - HEATMAP_LABEL_WIDTH - HEATMAP_GAP.px()).max(0.0);
        let mut block = row()
            .w(viewport)
            .min_w(0.0)
            .items_start()
            .gap_by(HEATMAP_GAP)
            .pad_b(Space::INLINE);
        if beside {
            block = block.margin_r(HEATMAP_SIDE_GAP);
        }
        block.child(weekdays).child(
            col()
                .key("stats-heatmap-scroll")
                .w(scroller)
                .min_w(0.0)
                .scroll_x()
                .scroll_edge_fade(8.0)
                .on_layout_tx(|s, [_, _, scroller_width, _], tx| {
                    Self::align_heatmap(s, scroller_width, tx);
                })
                .child(col().w(HEATMAP_GRID_WIDTH).child(months).child(grid)),
        )
    }

    fn align_heatmap(state: &mut AppState, scroller_width: f32, tx: &mut Tx) {
        if scroller_width >= HEATMAP_GRID_WIDTH {
            // The whole grid fits, so the next narrow layout owes a fresh
            // alignment instead of trusting the width aligned before.
            state.statistics.heatmap_aligned_width = 0.0;
            return;
        }
        if scroller_width <= 1.0
            || (state.statistics.heatmap_aligned_width - scroller_width).abs()
                <= 0.5
        {
            return;
        }
        state.statistics.heatmap_aligned_width = scroller_width;
        tx.scroll_into_view(format!(
            "statistics-heatmap-{}",
            HEATMAP_DAYS.saturating_sub(1)
        ));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one heatmap week needs its day window and level context"
    )]
    fn heatmap_column(
        &self,
        colors: Palette,
        start: i64,
        oldest: i64,
        today: i64,
        peak: usize,
        week: usize,
    ) -> El {
        let first = week.saturating_mul(DAYS);
        let mut column = col().gap_by(HEATMAP_GAP);
        for row_index in 0..DAYS {
            let index = first.saturating_add(row_index);
            let day = start.saturating_add(i64::try_from(index).unwrap_or(0));
            column = column.child(
                self.heatmap_cell(colors, index, day, oldest, today, peak),
            );
        }
        column
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one cell needs its day, window, and level context"
    )]
    fn heatmap_cell(
        &self,
        colors: Palette,
        index: usize,
        day: i64,
        oldest: i64,
        today: i64,
        peak: usize,
    ) -> El {
        let entry = self.heatmap_entry(day, oldest, today);
        let reviews = entry.map_or(0, |day| day.reviews);
        let level = if reviews == 0 || peak == 0 {
            0
        } else {
            u8::try_from(reviews.saturating_mul(4).div_euclid(peak))
                .unwrap_or(4)
                .clamp(1, 4)
        };
        let fill = match entry {
            None => colors.mantle,
            Some(_) if level == 0 => colors.surface0,
            Some(_) => level_fill(colors, level),
        };
        let name = format!(
            "{}, {} reviews",
            day_date(day, self.collection_start),
            reviews
        );
        let mut heat = el()
            .key(format!("statistics-heatmap-{index}"))
            .size(HEATMAP_CELL, HEATMAP_CELL)
            .rounded(Rounding::Chip)
            .fill(fill)
            .label(name.clone());
        // A day names itself and the reviews it holds. The pointer fills the
        // metrics above, so it also needs to know which day it rests on.
        if entry.is_some() {
            heat = heat.tip(name);
        }
        if self.hover == Some(day) || self.selected_day == Some(day) {
            heat = heat.outline(2.0, -2.0, colors.text);
        } else if day == today {
            heat = heat.outline(2.0, -2.0, colors.peach);
        }
        if entry.is_some() {
            // A press picks the day for pointers that cannot hover, and
            // picks it again to put the metrics back on today.
            heat = with_press(heat, day);
        }
        if entry.is_some() {
            // The tip takes the cell's hover callback for itself, so the hover
            // state the metrics above read sits on a wrapper around the cell.
            with_hover(el().child(heat), day)
        } else {
            heat
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a day is found inside the heatmap window"
    )]
    fn heatmap_entry(
        &self,
        day: i64,
        oldest: i64,
        today: i64,
    ) -> Option<&DayReviews> {
        if day < oldest || day > today {
            return None;
        }
        usize::try_from(today.saturating_sub(day))
            .ok()
            .filter(|&offset| offset < self.stats.days.len())
            .and_then(|offset| {
                self.stats.days.get(
                    self.stats
                        .days
                        .len()
                        .saturating_sub(1)
                        .saturating_sub(offset),
                )
            })
    }

    fn kpi(&self, colors: Palette) -> El {
        // Hover picks the day while the pointer rests on it. A tap picks it
        // until the next tap, which is how a finger reads the same metrics.
        let focused = self.hover.or(self.selected_day).and_then(|day| {
            self.stats.days.iter().find(|entry| entry.day == day)
        });
        let accuracy = focused
            .map_or_else(
                || self.stats.accuracy_percent(),
                DayReviews::accuracy_percent,
            )
            .map_or_else(|| String::from("–"), |value| format!("{value}%"));
        let millis = focused.map_or(self.stats.millis_today, |day| day.millis);
        let reviews =
            focused.map_or(self.stats.reviews_today, |day| day.reviews);
        let heading = focused.map_or_else(
            || String::from("Today"),
            |day| day_date(day.day, self.collection_start),
        );
        col()
            .gap_by(Space::units(5))
            .min_w(KPI_MIN_WIDTH)
            .margin_t(Space::SECTION)
            .child(
                row()
                    .key("stats-kpi-day")
                    .child(label(heading, 14.0, colors.text)),
            )
            .child(metric(
                "stats-kpi-reviews",
                "Reviews",
                grouped(reviews),
                "Reviews on this day, today's unless you hover or tap a day.",
                colors.mauve,
                colors,
            ))
            .child(metric(
                "stats-kpi-streak",
                "Streak",
                format!("{} days", self.stats.streak),
                "Days in a row with at least one review.",
                colors.peach,
                colors,
            ))
            .child(metric(
                "stats-kpi-accuracy",
                "Accuracy",
                accuracy,
                "The share of reviews you did not rate Again, today's unless you hover or tap a day.",
                colors.green,
                colors,
            ))
            .child(metric(
                "stats-kpi-time",
                "Time spent learning",
                duration_label(millis),
                "Time spent answering cards, today's unless you hover or tap a day.",
                colors.text,
                colors,
            ))
    }
}

fn with_hover(cell: El, day: i64) -> El {
    // The press that picks the day sits on the cell itself (see with_press).
    // This wrapper only tracks a hovering pointer resting on it.
    cell.cursor(rune::Cursor::Pointer).on_hover_change(
        move |state, inside, _tx| {
            set_hover(state, day, inside);
        },
    )
}

fn with_press(cell: El, day: i64) -> El {
    cell.on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
        toggle_selected_day(state, day);
    })
}

fn set_hover(state: &mut AppState, day: i64, inside: bool) {
    // A finger presses but never hovers, so only a hovering pointer picks
    // the day by resting on it. The press picks it on touch.
    if inside {
        if pointer::hovers() {
            state.statistics.hover = Some(day);
        }
    } else if state.statistics.hover == Some(day) {
        state.statistics.hover = None;
    }
}

fn toggle_selected_day(state: &mut AppState, day: i64) {
    let cache = &mut state.statistics;
    cache.selected_day = (cache.selected_day != Some(day)).then_some(day);
    if cache.selected_day.is_none() && cache.hover == Some(day) {
        // Clearing the pick must clear the resting hover on this day too,
        // or the metrics stay on it until the pointer leaves.
        cache.hover = None;
    }
}

fn activity_legend(colors: Palette) -> El {
    let mut cells = row().items_center().gap_by(Space::GROUP).child(label(
        "Less",
        13.0,
        colors.subtext,
    ));
    for (index, fill) in [
        colors.surface0,
        alpha(colors.mauve, 0.3),
        alpha(colors.mauve, 0.5),
        alpha(colors.mauve, 0.75),
        colors.mauve,
    ]
    .into_iter()
    .enumerate()
    {
        cells = cells.child(
            el().key(format!("stats-legend-swatch-{index}"))
                .size(14.0, 14.0)
                .rounded(Rounding::Mark)
                .fill(fill),
        );
    }
    cells.child(label("More", 13.0, colors.subtext))
}

fn error_state(state: &AppState, error: &str) -> El {
    let colors = state.colors();
    col()
        .w_full()
        .min_h(150.0)
        .items_center()
        .justify_center()
        .gap_by(Space::GROUP)
        .child(
            text("Could not load review history")
                .font(theme::text_style(14.0, 600.0))
                .color(colors.red),
        )
        .child(
            text(error)
                .max_lines(3)
                .font(theme::text_style(12.0, 400.0))
                .color(colors.subtext),
        )
        .child(
            components::button(
                Style::new(colors, state.theme()),
                Tone::Primary,
                &icons::REFRESH_CW,
                "Retry",
            )
            .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
                dispatch(app, UiAction::RetryStatistics, tx);
            }),
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a metric needs its key, label, value, help, and ink"
)]
fn metric(
    key: &'static str,
    name: &str,
    value: String,
    help: &'static str,
    hue: rune::Color,
    colors: Palette,
) -> El {
    col()
        .key(key)
        .tip(help)
        .child(label(name, 14.0, colors.subtext))
        .child(strong(value, 28.0, hue).margin_t(Space::INLINE))
}

fn level_fill(colors: Palette, level: u8) -> rune::Color {
    match level {
        1 => alpha(colors.mauve, 0.3),
        2 => alpha(colors.mauve, 0.5),
        3 => alpha(colors.mauve, 0.75),
        _ => colors.mauve,
    }
}

fn activity_summary(total_days: usize, total: usize, peak: usize) -> String {
    format!(
        "{total_days} days, {} reviews, max {}/day",
        grouped(total),
        grouped(peak)
    )
}

/// The month a week starts a new one in, or an empty label for the rest.
/// Narrow cells have no room for a label.
#[expect(
    clippy::too_many_arguments,
    reason = "a month label needs the week, its predecessor and the cell size"
)]
fn month_label(
    day: i64,
    previous: i64,
    cell: f32,
    collection_start: i64,
) -> String {
    if cell < 20.0 {
        return String::new();
    }
    let month = month_name(day, collection_start);
    if month == month_name(previous, collection_start) {
        String::new()
    } else {
        month
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a month cell needs its week, day, and cell size"
)]
fn month_cell(
    week: usize,
    week_start: i64,
    cell: f32,
    collection_start: i64,
) -> String {
    if week == 0 {
        return month_name(week_start, collection_start);
    }
    month_label(
        week_start,
        week_start.saturating_sub(7),
        cell,
        collection_start,
    )
}
