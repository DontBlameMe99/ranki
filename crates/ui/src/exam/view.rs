//! Exam date dialog layout: fields, the preview block, and the footer.

use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::Projection;
use rune::El;
use rune::Key;
use rune::KeyEvent;
use rune::TextEdit;
use rune::TextStyle;
use rune::Tx;
use rune::col;
use rune::row;
use rune::text;
use rune_kit as kit;

use crate::app::State as AppState;
use crate::components::ButtonTone;
use crate::components::dialog_button;
use crate::settings::widgets::STEPPER_WIDTH;
use crate::theme::BUTTON_HEIGHT;
use crate::theme::Palette;
use crate::theme::SPACE_GROUP;
use crate::theme::SPACE_RELATED;
use crate::theme::Style;

use super::State;
use super::calendar::calendar;
use super::close;
use super::local_day;
use super::now_secs;
use super::refresh_preview;
use super::remove;
use super::save;

#[expect(
    clippy::too_many_arguments,
    reason = "the body takes the form, the kit, the palette and the preview"
)]
pub(super) fn body(
    ui: &State,
    kit: &kit::Kit,
    colors: Palette,
    preview: Option<&ExamStatus>,
) -> El {
    let today = local_day(now_secs());
    let mut fields = col()
        .key("exam-fields")
        .w_full()
        .gap(SPACE_RELATED)
        .child(calendar(ui, colors, today))
        .child(buffer_field(kit, ui));
    fields = fields.child(text_field(
        kit,
        "Review cap",
        "The most reviews a day may hold while the plan paces this deck.",
        &ui.review_cap,
        "200",
        |state: &mut AppState| &mut state.exam.review_cap,
    ));
    fields = fields.child(preview_block(colors, ui, preview));
    fields
}

#[expect(
    clippy::too_many_arguments,
    reason = "a field is its label, help, value, placeholder and state accessor"
)]
fn text_field(
    kit: &kit::Kit,
    label: &'static str,
    help: &'static str,
    edit: &TextEdit,
    placeholder: &'static str,
    access: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    kit::Field::new()
        .label(label)
        .control(
            kit::TextInput::new(edit)
                .label(label)
                .placeholder(placeholder)
                .width(None)
                .on_edit(access)
                .on_change(|state: &mut AppState, _tx: &mut Tx| {
                    refresh_preview(state);
                })
                .build(kit),
        )
        .build(kit)
        .help(help)
}

fn buffer_field(kit: &kit::Kit, ui: &State) -> El {
    kit::Field::new()
        .label("Buffer days")
        .control(
            kit::NumberField::new(&ui.buffer)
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
                .build(kit),
        )
        .build(kit)
        .key("exam-buffer")
        .help(
            "Days before the exam that stop new cards and keep reviews, so what you learned settles.",
        )
}

fn preview_block(
    colors: Palette,
    ui: &State,
    preview: Option<&ExamStatus>,
) -> El {
    let mut block = col()
        .key("exam-preview")
        .w_full()
        .gap(SPACE_GROUP)
        .padding(SPACE_RELATED)
        .radius(12.0)
        .fill(colors.surface0);
    let Some(status) = preview else {
        return block.child(
            text("Set a date to see the plan")
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.subtext),
        );
    };
    let projection = &status.projection;
    let covered = projection.unseen.saturating_sub(projection.shortfall.cards);
    block = block
        .child(stat_row(
            colors,
            "Cards left",
            format!("{} ({} covered)", projection.unseen, covered),
        ))
        .child(stat_row(
            colors,
            "Days",
            format!("{} to the exam", projection.days_left),
        ))
        .child(stat_row(
            colors,
            "Pace",
            format!("{} new a day", projection.applied),
        ))
        .child(stat_row(
            colors,
            "Peak reviews",
            projection.peak.to_string(),
        ))
        .child(stat_row(
            colors,
            "Coverage",
            format!("{:.0}% on exam day", coverage(projection) * 100.0),
        ));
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

fn stat_row(colors: Palette, label: &'static str, value: String) -> El {
    row()
        .w_full()
        .gap(SPACE_GROUP)
        .items_center()
        .child(
            text(label)
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.subtext)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(value)
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text),
        )
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the footer answers its width and whether a plan is stored"
)]
pub(super) fn footer(style: Style, narrow: bool, stored: bool) -> El {
    let cancel = dialog_button(
        style,
        ButtonTone::Neutral,
        "exam-cancel",
        "Cancel",
        None,
    )
    .on_press_tx(|state: &mut AppState, _tx: &mut Tx| close(state));
    let save =
        dialog_button(style, ButtonTone::Primary, "exam-save", "Save", None)
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| save(state));
    let mut actions = row().items_center().gap(SPACE_RELATED);
    if stored {
        actions = actions.child(
            dialog_button(
                style,
                ButtonTone::Danger,
                "exam-remove",
                "Remove",
                None,
            )
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| remove(state)),
        );
    }
    actions = actions.child(cancel).child(save);
    if narrow {
        col().w_full().gap(SPACE_RELATED).child(actions)
    } else {
        row().w_full().justify_end().child(actions)
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only dialog keys are consumed; every other key continues"
)]
pub(super) fn key_preview(
    app: &mut AppState,
    event: &KeyEvent,
    _tx: &mut Tx,
) -> bool {
    match event.key {
        Key::Escape => {
            close(app);
            true
        }
        Key::Enter => {
            save(app);
            true
        }
        _ => false,
    }
}
