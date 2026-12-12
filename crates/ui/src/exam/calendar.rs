//! The exam date picker: a month grid of selectable days.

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

/// The picker block: the month header, the weekday row, six weeks and, on
/// desktop, the chosen date. The grid fills the width it is given, so every
/// cell stays a comfortable tap target at phone width. On a phone the sheet
/// gives the grid the full window width and the rows and steppers grow to
/// the touch target. The chosen date then sits pinned in the footer, where
/// the scroll and a soft keyboard cannot cover it.
#[expect(
    clippy::too_many_arguments,
    reason = "a picker is its state, palette, today and form factor"
)]
pub(super) fn calendar(
    ui: &State,
    colors: Palette,
    today: i64,
    mobile: bool,
) -> El {
    let row_height = if mobile {
        MOBILE_TOUCH_TARGET
    } else {
        ROW_HEIGHT
    };
    let month = month_of(ui.month);
    let mut weeks = col().w_full().gap_by(GAP);
    let mut day = month.first.saturating_sub(month.lead);
    for _ in 0..6 {
        let mut week = row().w_full().gap_by(GAP);
        for _ in 0..7 {
            week = week
                .child(day_cell(ui, colors, today, &month, day, row_height));
            day = day.saturating_add(1);
        }
        weeks = weeks.child(week);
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
        .child(month_header(colors, &month, mobile))
        .child(names)
        .child(weeks);
    if !mobile {
        picker = picker.child(
            text(date_label(ui.date))
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text)
                .margin_t(Space::INLINE),
        );
    }
    picker
}

fn month_header(colors: Palette, month: &Month, mobile: bool) -> El {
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
        .child(step_button(
            colors,
            "exam-month-prev",
            &icons::DECK_CHEVRON_LEFT,
            -1,
            "Previous month",
            mobile,
        ))
        .child(step_button(
            colors,
            "exam-month-next",
            &icons::DECK_CHEVRON_RIGHT,
            1,
            "Next month",
            mobile,
        ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a step button is its colors, key, glyph, direction and label"
)]
fn step_button(
    colors: Palette,
    key: &'static str,
    glyph: &'static Icon,
    step: i32,
    label: &'static str,
    mobile: bool,
) -> El {
    let (width, height) = if mobile {
        (MOBILE_TOUCH_TARGET, MOBILE_TOUCH_TARGET)
    } else {
        (28.0, ROW_HEIGHT)
    };
    row()
        .key(key)
        .w(width)
        .h(height)
        .items_center()
        .justify_center()
        .rounded(Rounding::Chip)
        .hover_fill(colors.surface1)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label)
        .tip(label)
        .child(components::icon(glyph, 14.0, colors.subtext))
        .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
            shift_month(state, step);
        })
}

#[expect(
    clippy::too_many_arguments,
    reason = "a cell takes the picker, the month it belongs to and the day"
)]
fn day_cell(
    ui: &State,
    colors: Palette,
    today: i64,
    month: &Month,
    day: i64,
    row_height: f32,
) -> El {
    let in_month =
        day >= month.first && day < month.first.saturating_add(month.len);
    let selectable = day > today;
    let selected = day == ui.date;
    let number =
        date_of(day).map_or_else(String::new, |date| date.day().to_string());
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
    if selectable && in_month {
        let label = date_label(day);
        cell = cell
            .hover_fill(colors.surface1)
            .cursor(Cursor::Pointer)
            .role("button")
            .label(label)
            .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                pick(state, day);
            });
    }
    cell
}
