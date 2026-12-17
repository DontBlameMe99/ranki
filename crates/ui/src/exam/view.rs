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
use crate::components::BuildButton as _;
use crate::components::Tone;
use crate::icons;
use crate::settings::widgets::STEPPER_WIDTH;
use crate::theme::Palette;
use crate::theme::Style;
use crate::theme::{BUTTON_HEIGHT, Bordered, Rounding};

use super::State;
use super::calendar::ExamCalendar;
use super::local_day;
use super::refresh_preview;
use super::remove;
use super::save;
use crate::app::now_secs;
use crate::theme::Pad;
use crate::theme::Space;

pub(super) struct ExamView<'a> {
    pub(super) ui: &'a State,
    pub(super) kit: &'a kit::Kit,
    pub(super) colors: Palette,
    pub(super) preview: Option<&'a ExamStatus>,
    pub(super) mobile: bool,
}

impl ExamView<'_> {
    pub(super) fn body(&self) -> El {
        let ui = self.ui;
        let kit = self.kit;
        let colors = self.colors;
        let mobile = self.mobile;
        let today = local_day(now_secs());
        let fields_gap = if mobile { Space::INLINE } else { Space::GROUP };
        let mut fields = col()
            .key("exam-fields")
            .w_full()
            .gap_by(fields_gap)
            .child(
                ExamCalendar {
                    ui,
                    colors,
                    today,
                    mobile,
                }
                .build(),
            )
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
        fields = fields.child(self.preview_block());
        fields
    }

    fn preview_block(&self) -> El {
        let colors = self.colors;
        let ui = self.ui;
        let mobile = self.mobile;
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
        let Some(status) = self.preview else {
            return block.child(
                text("Set a date to see the plan")
                    .font(TextStyle::new(13.0, 400.0))
                    .color(colors.subtext),
            );
        };
        let projection = &status.projection;
        let covered =
            projection.unseen.saturating_sub(projection.shortfall.cards);
        block = block.child(self.stat_rows(projection));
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

    fn stat_rows(&self, projection: &Projection) -> El {
        let gap = if self.mobile {
            Space::GROUP
        } else {
            Space::INLINE
        };
        let covered =
            projection.unseen.saturating_sub(projection.shortfall.cards);
        col()
            .w_full()
            .gap_by(gap)
            .child(self.stat_row(ExamStat::CardsLeft, projection).tip(format!(
                "{} of {} cards are covered by the plan before exam day.",
                covered, projection.unseen
            )))
            .child(self.stat_row(ExamStat::Days, projection))
            .child(self.stat_row(ExamStat::Pace, projection))
            .child(self.stat_row(ExamStat::PeakReviews, projection))
            .child(self.stat_row(ExamStat::Coverage, projection))
    }

    fn stat_row(&self, stat: ExamStat, projection: &Projection) -> El {
        let colors = self.colors;
        let label = stat.label();
        let gloss = stat.gloss();
        let value = stat.value(projection);
        let mut words = row()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap_by(Space::GROUP)
            .child(
                text(label)
                    .font(TextStyle::new(13.0, 400.0))
                    .color(colors.subtext),
            );
        if let Some(caption) = gloss {
            words = words.child(
                text(caption)
                    .font(TextStyle::new(11.0, 400.0))
                    .color(colors.subtext)
                    .min_w(0.0)
                    .truncate()
                    .help_when_truncated(caption),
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
#[derive(Clone, Copy)]
enum ExamStat {
    CardsLeft,
    Days,
    Pace,
    PeakReviews,
    Coverage,
}

impl ExamStat {
    const fn label(self) -> &'static str {
        match self {
            Self::CardsLeft => "Cards left",
            Self::Days => "Days",
            Self::Pace => "Pace",
            Self::PeakReviews => "Peak reviews",
            Self::Coverage => "Coverage",
        }
    }

    const fn gloss(self) -> Option<&'static str> {
        match self {
            Self::CardsLeft | Self::Days => None,
            Self::Pace => Some("new cards each day"),
            Self::PeakReviews => Some("most reviews on any one day"),
            Self::Coverage => Some("mean memory"),
        }
    }

    fn value(self, projection: &Projection) -> String {
        match self {
            Self::CardsLeft => {
                let covered = projection
                    .unseen
                    .saturating_sub(projection.shortfall.cards);
                format!("{} ({} covered)", projection.unseen, covered)
            }
            Self::Days => format!("{} to the exam", projection.days_left),
            Self::Pace => format!("{} new a day", projection.applied),
            Self::PeakReviews => projection.peak.to_string(),
            Self::Coverage => {
                format!("{:.0}% on exam day", coverage(projection) * 100.0)
            }
        }
    }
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

pub(super) fn footer(
    style: Style,
    stored: bool,
    blocked: Option<&String>,
) -> El {
    let mut actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap_by(Space::RELATED);
    if stored {
        actions = actions.child(
            components::Button::new(style, Tone::Destructive, &icons::TRASH)
                .key("exam-remove")
                .app("Remove")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    remove(state);
                }),
        );
    }
    let mut save_button =
        components::Button::new(style, Tone::Primary, &icons::SAVE)
            .key("exam-save")
            .app("Save");
    if blocked.is_some() {
        save_button = save_button.disabled(true).dim(DISABLED_ALPHA);
    } else {
        save_button = save_button
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| save(state));
    }
    actions.child(save_button)
}
