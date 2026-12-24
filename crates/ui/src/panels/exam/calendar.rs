use crate::components::Tip;
use chrono::Datelike as _;
use rune::Cursor;
use rune::El;
use rune::Icon;
use rune::TextStyle;
use rune::Tx;
use rune::col;
use rune::el;
use rune::row;
use rune::text;

use crate::app::State as AppState;
use crate::components;
use crate::icons;
use crate::theme::alpha;
use crate::theme::{Bordered, MOBILE_TOUCH_TARGET, Palette, Rounding};

use super::Month;
use super::State;
use super::date_label;
use super::date_of;
use super::month_of;
use super::pick;
use super::shift_month;
use crate::theme::Pad;
use crate::theme::Space;

const ROW_HEIGHT: f32 = 30.0;
const GAP: Space = Space::INLINE;
const WEEKDAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

pub(super) struct ExamCalendar<'a> {
    pub(super) ui: &'a State,
    pub(super) colors: Palette,
    pub(super) today: i64,
    pub(super) mobile: bool,
}

impl ExamCalendar<'_> {
    pub(super) fn build(self) -> El {
        let mobile = self.mobile;
        let colors = self.colors;
        let month = month_of(self.ui.month);
        let week_gap = if mobile { Space::NONE } else { GAP };
        let days = (0..42)
            .map(|offset| {
                month
                    .first
                    .saturating_sub(month.lead)
                    .saturating_add(offset)
            })
            .collect::<Vec<_>>();
        let mut weeks = col().w_full().gap_by(week_gap);
        for week in days.chunks(7) {
            weeks = weeks.child(self.week_row(&month, week));
        }
        let mut names = row().w_full().items_center().gap_by(GAP);
        for name in WEEKDAYS {
            names = names.child(
                el().grow(1.0).items_center().justify_center().child(
                    text(name)
                        .font(TextStyle::new(11.0, 500.0))
                        .color(colors.overlay),
                ),
            );
        }
        let mut picker = col()
            .key("exam-calendar")
            .role("group")
            .label("Exam date")
            .w_full()
            .gap_by(Space::INLINE)
            .rounded(Rounding::Control)
            .fill(colors.surface0);
        picker = if mobile {
            picker
                .pad_t(Space::INLINE)
                .pad_b(Space::INLINE)
                .pad_x(Space::RELATED)
        } else {
            picker.pad(Space::RELATED)
        };
        picker = picker
            .child(self.month_header(&month))
            .child(names)
            .child(weeks);
        picker = picker.child(
            text(date_label(self.ui.date))
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text)
                .margin_t(Space::INLINE),
        );
        picker
    }

    fn month_header(&self, month: &Month) -> El {
        let colors = self.colors;
        let label = if month.label.is_empty() {
            String::from("Choose a date")
        } else {
            month.label.clone()
        };
        row()
            .w_full()
            .items_center()
            .gap_by(GAP)
            .child(
                text(label)
                    .font(TextStyle::new(14.0, 700.0))
                    .color(colors.text)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(self.step(MonthStep::Previous))
            .child(self.step(MonthStep::Next))
    }

    fn step(&self, direction: MonthStep) -> El {
        let colors = self.colors;
        let mobile = self.mobile;
        let (width, height) = if mobile {
            (MOBILE_TOUCH_TARGET, MOBILE_TOUCH_TARGET)
        } else {
            (28.0, ROW_HEIGHT)
        };
        let step = direction.step();
        row()
            .key(direction.key())
            .w(width)
            .h(height)
            .items_center()
            .justify_center()
            .rounded(Rounding::Chip)
            .hover_fill(colors.surface1)
            .cursor(Cursor::Pointer)
            .role("button")
            .label(direction.label())
            .tip(direction.label())
            .child(components::icon(direction.glyph(), 14.0, colors.subtext))
            .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                shift_month(state, step);
            })
    }

    fn week_row(&self, month: &Month, days: &[i64]) -> El {
        let mut week = row().w_full().gap_by(GAP);
        for day in days {
            week = week.child(self.day_cell(month, *day));
        }
        week
    }

    fn day_cell(&self, month: &Month, day: i64) -> El {
        let colors = self.colors;
        let today = self.today;
        let ui = self.ui;
        let row_height = if self.mobile {
            MOBILE_TOUCH_TARGET
        } else {
            ROW_HEIGHT
        };
        let in_month =
            day >= month.first && day < month.first.saturating_add(month.len);
        let selectable = day > today;
        let selected = day == ui.date;
        let number = date_of(day)
            .map_or_else(String::new, |date| date.day().to_string());
        let key = format!(
            "exam-day-{}",
            date_of(day).map_or_else(String::new, |date| date
                .format("%Y-%m-%d")
                .to_string())
        );
        let (fill, ink, weight) = if selected {
            (colors.mauve, colors.crust, 700.0)
        } else if in_month && day == today {
            (alpha(colors.text, 0.0), colors.mauve, 600.0)
        } else if selectable && in_month {
            (alpha(colors.text, 0.0), colors.text, 500.0)
        } else {
            (alpha(colors.text, 0.0), colors.overlay, 400.0)
        };
        let mut cell = row()
            .key(key)
            .grow(1.0)
            .h(row_height)
            .items_center()
            .justify_center()
            .rounded(Rounding::Chip)
            .fill(fill)
            .child(text(number).font(TextStyle::new(12.0, weight)).color(ink));
        let pick_day = move |state: &mut AppState, _tx: &mut Tx| {
            pick(state, day);
        };
        if selectable && in_month {
            let label = date_label(day);
            cell = cell
                .hover_fill(colors.surface1)
                .cursor(Cursor::Pointer)
                .role("button")
                .label(label)
                .on_press_tx(pick_day);
        }
        cell
    }
}

#[derive(Clone, Copy)]
enum MonthStep {
    Previous,
    Next,
}

impl MonthStep {
    const fn key(self) -> &'static str {
        match self {
            Self::Previous => "exam-month-prev",
            Self::Next => "exam-month-next",
        }
    }

    const fn glyph(self) -> &'static Icon {
        match self {
            Self::Previous => &icons::DECK_CHEVRON_LEFT,
            Self::Next => &icons::DECK_CHEVRON_RIGHT,
        }
    }

    const fn step(self) -> i32 {
        match self {
            Self::Previous => -1,
            Self::Next => 1,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Previous => "Previous month",
            Self::Next => "Next month",
        }
    }
}
