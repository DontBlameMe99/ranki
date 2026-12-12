//! Exam date dialog layout: fields, the preview block, and the footer.

use crate::components::Tip;
use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::Projection;
use rune::El;
use rune::TextStyle;
use rune::Tx;
use rune::col;
use rune::row;
use rune::text;
use rune_kit as kit;

use crate::app::State as AppState;
use crate::components;
use crate::components::Tone;
use crate::components::dialog_button;
use crate::icons;
use crate::settings::widgets::STEPPER_WIDTH;
use crate::theme::Palette;
use crate::theme::Style;
use crate::theme::{BUTTON_HEIGHT, Bordered, Rounding};

use super::State;
use super::calendar::calendar;
use super::local_day;
use super::now_secs;
use super::refresh_preview;
use super::remove;
use super::save;
use crate::theme::Pad;
use crate::theme::Space;

#[expect(
    clippy::too_many_arguments,
    reason = "the body takes the form, the kit, the palette and the preview"
)]
pub(super) fn body(
    ui: &State,
    kit: &kit::Kit,
    colors: Palette,
    preview: Option<&ExamStatus>,
    mobile: bool,
) -> El {
    let today = local_day(now_secs());
    let fields_gap = if mobile { Space::GROUP } else { Space::RELATED };
    let mut fields = col()
        .key("exam-fields")
        .w_full()
        .gap_by(fields_gap)
        .child(calendar(ui, colors, today, mobile))
        .child(buffer_field(kit, ui));
    fields = fields.child(
        components::LabelledField::new(kit, "Review cap", &ui.review_cap)
            .help("The maximum reviews this plan allows in one day. Extra reviews move to later days.")
            .placeholder("200")
            .on_edit(|state: &mut AppState| &mut state.exam.review_cap)
            .on_change(|state: &mut AppState, _tx: &mut Tx| {
                refresh_preview(state);
            })
            .build(),
    );
    fields = fields.child(preview_block(colors, ui, preview, mobile));
    fields
}

fn buffer_field(kit: &kit::Kit, ui: &State) -> El {
    let control = kit::NumberField::new(&ui.buffer)
        .label("Buffer days")
        .range(0.0..=f64::from(ExamPlan::MAX_BUFFER_DAYS))
        .integer()
        .allow_empty(false)
        .stepper(true)
        .suffix("days")
        .height(BUTTON_HEIGHT)
        .width(Some(STEPPER_WIDTH))
        .on_edit(|state: &mut AppState| &mut state.exam.buffer)
        .on_change(|state: &mut AppState, _days: Option<f64>| {
            refresh_preview(state);
        })
        .build(kit);
    components::text_field(
        kit::Field::new()
            .label("Buffer days")
            .control(components::land(control))
            .build(kit),
    )
    .key("exam-buffer")
    .tip("Days before the exam when new cards stop and reviews continue.")
}
#[expect(
    clippy::too_many_arguments,
    reason = "the preview takes its palette, form state, projection and form factor"
)]
fn preview_block(
    colors: Palette,
    ui: &State,
    preview: Option<&ExamStatus>,
    mobile: bool,
) -> El {
    let mut block = col()
        .key("exam-preview")
        .w_full()
        .rounded(Rounding::Control)
        .fill(colors.surface0);
    block = if mobile {
        block
            .gap_by(Space::INLINE)
            .pad_x(Space::RELATED)
            .pad_t(Space::INLINE)
            .pad_b(Space::NONE)
    } else {
        block.gap_by(Space::GROUP).pad(Space::RELATED)
    };
    let Some(status) = preview else {
        return block.child(
            text("Set a date to see the plan")
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.subtext),
        );
    };
    let projection = &status.projection;
    let covered = projection.unseen.saturating_sub(projection.shortfall.cards);
    let row_gap = if mobile { Space::INLINE } else { Space::GROUP };
    block = block.child(stat_rows(colors, projection, row_gap));
    if projection.behind {
        block = block.child(
            text(format!("{} is below the pace", ui.name))
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.peach),
        );
    }
    if projection.feasible() {
        return block;
    }
    block = block.child(
        text(shortfall_text(projection, covered))
            .font(TextStyle::new(13.0, 600.0))
            .color(colors.peach)
            .wrap()
            .min_w(0.0),
    );
    block.child(
        text(format!(
            "Raise the cap, shrink the buffer, or cover {}%.",
            percent(covered, projection.unseen)
        ))
        .font(TextStyle::new(13.0, 400.0))
        .color(colors.subtext)
        .wrap()
        .min_w(0.0),
    )
}
fn stat_rows(colors: Palette, projection: &Projection, gap: Space) -> El {
    let covered = projection.unseen.saturating_sub(projection.shortfall.cards);
    col()
        .w_full()
        .gap_by(gap)
        .child(
            stat_row(
                colors,
                "Cards left",
                None,
                format!("{} ({} covered)", projection.unseen, covered),
            )
            .tip(format!(
                "{} of {} cards are covered by the plan before exam day.",
                covered, projection.unseen
            )),
        )
        .child(stat_row(
            colors,
            "Days",
            None,
            format!("{} to the exam", projection.days_left),
        ))
        .child(stat_row(
            colors,
            "Pace",
            Some("new cards each day"),
            format!("{} new a day", projection.applied),
        ))
        .child(stat_row(
            colors,
            "Peak reviews",
            Some("most reviews on any one day"),
            projection.peak.to_string(),
        ))
        .child(stat_row(
            colors,
            "Coverage",
            Some("expected memory"),
            format!("{:.0}% on exam day", coverage(projection) * 100.0),
        ))
}

fn shortfall_text(projection: &Projection, covered: u32) -> String {
    if projection.shortfall.cards > 0 {
        return format!(
            "Only {} of {} cards fit before the exam",
            covered, projection.unseen
        );
    }
    format!(
        "The busiest day reaches {} reviews, {} over the cap",
        projection.peak, projection.shortfall.peak_over
    )
}

const fn coverage(projection: &Projection) -> f32 {
    if projection.coverage.is_finite() {
        projection.coverage.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn percent(covered: u32, unseen: u32) -> u32 {
    let total = unseen.max(1);
    covered
        .saturating_mul(100)
        .saturating_add(total.div_euclid(2))
        .div_euclid(total)
        .min(100)
}
#[expect(
    clippy::too_many_arguments,
    reason = "a stat row is its palette, label, gloss and value"
)]
fn stat_row(
    colors: Palette,
    label: &'static str,
    gloss: Option<&'static str>,
    value: String,
) -> El {
    let mut words = row()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap_by(Space::INLINE)
        .child(
            text(label)
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.subtext),
        );
    if let Some(caption) = gloss {
        words = words.child(
            text(caption)
                .font(TextStyle::new(11.0, 400.0))
                .color(colors.overlay),
        );
    }
    row()
        .w_full()
        .gap_by(Space::GROUP)
        .items_center()
        .child(words)
        .child(
            text(value)
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text),
        )
}

/// Why Save stays blocked for a projection that cannot fit, in plain words.
/// A feasible plan, or a preview with no usable projection yet, blocks
/// nothing and the footer keeps its enabled Save.
pub(super) fn blocked_reason(preview: Option<&ExamStatus>) -> Option<String> {
    let status = preview?;
    if status.projection.feasible() {
        return None;
    }
    let covered = status
        .projection
        .unseen
        .saturating_sub(status.projection.shortfall.cards);
    Some(shortfall_text(&status.projection, covered))
}

const DISABLED_ALPHA: f32 = 0.45;

#[expect(
    clippy::too_many_arguments,
    reason = "a footer is its style, stored flag, block reason and chosen date"
)]
pub(super) fn footer(
    style: Style,
    stored: bool,
    blocked: Option<&String>,
    chosen_date: Option<String>,
) -> El {
    let colors = style.colors;
    let mut actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap_by(Space::RELATED);
    if stored {
        actions = actions.child(
            dialog_button(
                style,
                Tone::Destructive,
                &icons::TRASH,
                "exam-remove",
                "Remove",
                None,
            )
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| remove(state)),
        );
    }
    let mut save_button = dialog_button(
        style,
        Tone::Primary,
        &icons::SAVE,
        "exam-save",
        "Save",
        None,
    );
    if let Some(reason) = blocked {
        actions = actions.child(
            text(reason.clone())
                .key("exam-save-blocked")
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.peach)
                .wrap()
                .min_w(0.0)
                .grow(1.0),
        );
        save_button = save_button.disabled(true).dim(DISABLED_ALPHA);
    } else {
        save_button = save_button
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| save(state));
    }
    actions = actions.child(save_button);
    let Some(date) = chosen_date else {
        return actions;
    };
    col()
        .w_full()
        .gap_by(Space::GROUP)
        .child(
            row().w_full().justify_center().child(
                text(date)
                    .key("exam-chosen-date")
                    .font(TextStyle::new(13.0, 600.0))
                    .color(colors.text),
            ),
        )
        .child(actions)
}
