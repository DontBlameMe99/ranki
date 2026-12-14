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
    DAYS, DayReviews, WEEKDAYS, day_date, heatmap_start, month_name,
};
use super::{
    CARD_PADDING_X, State, card, duration_label, grouped, label, strong,
};

const HEATMAP_CELL: f32 = 28.0;
const HEATMAP_GAP: Space = Space::GROUP;
const HEATMAP_LABEL_WIDTH: f32 = 25.56;
const KPI_MIN_WIDTH: f32 = 170.0;
const HEATMAP_SIDE_GAP: Space = Space::units(12);
const HEATMAP_MIN_WEEKS: usize = 24;
const HEATMAP_MAX_WEEKS: usize = 52;

fn heatmap_grid_width(weeks: usize) -> f32 {
    let mut width = 0.0;
    for week in 0..weeks {
        if week > 0 {
            width += HEATMAP_GAP.px();
        }
        width += HEATMAP_CELL;
    }
    width
}

fn weeks_fit(viewport: f32) -> usize {
    let scroller = (viewport - HEATMAP_LABEL_WIDTH - HEATMAP_GAP.px()).max(0.0);
    let mut weeks = 0_usize;
    while weeks < HEATMAP_MAX_WEEKS
        && heatmap_grid_width(weeks.saturating_add(1)) <= scroller
    {
        weeks = weeks.saturating_add(1);
    }
    weeks
}

fn weeks_for(viewport: f32) -> usize {
    weeks_fit(viewport).clamp(HEATMAP_MIN_WEEKS, HEATMAP_MAX_WEEKS)
}
const ACTIVITY_HEADER_FIT: f32 = 440.0;

impl State {
    pub(super) fn activity(&self, state: &AppState, width: f32) -> El {
        let colors = state.colors();
        let inner = (width - 2.0 * CARD_PADDING_X.px()).max(0.0);
        let beside_viewport = inner - HEATMAP_SIDE_GAP.px() - KPI_MIN_WIDTH;
        let beside = weeks_fit(beside_viewport) >= HEATMAP_MIN_WEEKS;
        let viewport = if beside { beside_viewport } else { inner };
        let weeks = weeks_for(viewport);
        let days = weeks.saturating_mul(DAYS);
        let window = self
            .stats
            .days
            .get(self.stats.days.len().saturating_sub(days)..)
            .unwrap_or_default();
        let peak = window.iter().map(|day| day.reviews).max().unwrap_or(0);
        let total = window
            .iter()
            .fold(0_usize, |sum, day| sum.saturating_add(day.reviews));
        let panel = card(
            colors,
            "stats-card-activity",
            "Review activity",
            Some(activity_summary(days, total, peak)),
            Some(if inner < ACTIVITY_HEADER_FIT {
                activity_legend(colors)
            } else {
                activity_legend(colors).margin_t(Space::INLINE)
            }),
        );
        if let Some(error) = &self.error {
            return panel.child(error_state(state, error));
        }
        panel.child(
            row()
                .w_full()
                .flex_wrap()
                .items_start()
                .justify_between()
                .child(self.heatmap(colors, peak, viewport, weeks, beside))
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
        viewport: f32,
        weeks: usize,
        beside: bool,
    ) -> El {
        let grid_width = heatmap_grid_width(weeks);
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
            i64::try_from(weeks.saturating_sub(1).saturating_mul(DAYS))
                .unwrap_or(0),
        );
        let mut months = row()
            .w(grid_width)
            .h(16.0)
            .gap_by(HEATMAP_GAP)
            .margin_b(HEATMAP_GAP)
            .equal_columns(weeks);
        for week in 0..weeks {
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
            .w(grid_width)
            .gap_by(HEATMAP_GAP)
            .equal_columns(weeks)
            .key("statistics-heatmap-grid");
        for week in 0..weeks {
            grid = grid.child(
                self.heatmap_column(colors, start, oldest, today, peak, week),
            );
        }
        let block_width = (HEATMAP_LABEL_WIDTH + HEATMAP_GAP.px() + grid_width)
            .min(viewport)
            .max(0.0);
        let scroller =
            (block_width - HEATMAP_LABEL_WIDTH - HEATMAP_GAP.px()).max(0.0);
        let mut block = row()
            .w(block_width)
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
                .on_layout_tx(move |s, [_, _, scroller_width, _], tx| {
                    Self::align_heatmap(s, scroller_width, tx, weeks);
                })
                .child(col().w(grid_width).child(months).child(grid)),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "alignment needs the scroller width and the week count"
    )]
    fn align_heatmap(
        state: &mut AppState,
        scroller_width: f32,
        tx: &mut Tx,
        weeks: usize,
    ) {
        if scroller_width >= heatmap_grid_width(weeks) {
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
            weeks.saturating_mul(DAYS).saturating_sub(1)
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
        if entry.is_some() {
            heat = heat.tip(name);
        }
        if self.hover == Some(day) || self.selected_day == Some(day) {
            heat = heat.outline(2.0, -2.0, colors.text);
        } else if day == today {
            heat = heat.outline(2.0, -2.0, colors.peach);
        }
        if entry.is_some() {
            heat = with_press(heat, day);
        }
        if entry.is_some() {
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

#[cfg(test)]
mod tests {
    use super::{
        HEATMAP_GAP, HEATMAP_LABEL_WIDTH, heatmap_grid_width, weeks_fit,
        weeks_for,
    };

    #[test]
    fn grid_width_matches_cells_and_gaps() {
        assert!((heatmap_grid_width(24) - 856.0).abs() < 0.01);
        assert!((heatmap_grid_width(1) - 28.0).abs() < 0.01);
        assert!((heatmap_grid_width(0)).abs() < 0.01);
    }

    #[test]
    fn weeks_fit_counts_whole_cells_in_the_viewport() {
        let exact =
            HEATMAP_LABEL_WIDTH + HEATMAP_GAP.px() + heatmap_grid_width(24);
        assert_eq!(weeks_fit(exact), 24);
        assert_eq!(weeks_fit(exact - 1.0), 23);
        assert_eq!(weeks_fit(0.0), 0);
    }

    #[test]
    fn weeks_for_clamps_to_the_rendered_range() {
        assert_eq!(weeks_for(286.0), 24);
        assert_eq!(weeks_for(1_350.0), 36);
        assert_eq!(weeks_for(10_000.0), 52);
    }
}
