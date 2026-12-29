use crate::STEPPER_WIDTH;
use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::LeechAction;
use rune::{Align, Color, Cursor, El, col, el, row, text};
use rune_kit as kit;

use crate::{
    ThemeChoice,
    app::{self, State as AppState, UiAction},
    components, icons,
    theme::{
        BUTTON_HEIGHT, Bordered, Edge, Palette, Rounding, control_border,
        muted_ink, text_style,
    },
};

use super::study::{
    self, DAYS, MAX_LEECH_THRESHOLD, easy_day_choice, set_leech_action,
    set_leech_enabled, set_leech_threshold, set_rollover,
};
use super::widgets::{
    SettingCopy, SettingsCardKind, SettingsView, card_kit, subsection,
};

struct AppearanceCard<'a> {
    state: &'a AppState,
    view: SettingsView,
}

impl AppearanceCard<'_> {
    fn theme_row(&self, index: usize) -> El {
        let colors = self.view.colors;
        self.view
            .row(
                SettingCopy::Theme,
                components::Segmented::new(
                    "appearance-theme",
                    "Theme",
                    &["Light", "Dark", "System"],
                )
                .selected(Some(index))
                .on_pick(|s: &mut AppState, picked, tx| {
                    let choice = match picked {
                        0 => ThemeChoice::Light,
                        1 => ThemeChoice::Dark,
                        _ => ThemeChoice::System,
                    };
                    app::dispatch(s, &UiAction::SetTheme(choice), tx);
                })
                .build(colors),
            )
            .tip("Light and Dark pin the appearance. System matches your operating system's light or dark setting.")
    }

    fn amoled_row(&self) -> El {
        let kit = card_kit(self.state);
        let amoled = self.state.options.amoled;
        let control = kit::Switch::new(amoled)
            .label("AMOLED")
            .hide_label()
            .on_toggle_tx(move |s: &mut AppState, tx| {
                app::dispatch(s, &UiAction::SetAmoled(!amoled), tx);
            })
            .build(&kit)
            .cursor(Cursor::Pointer)
            .key("appearance-amoled");
        self.view.row(SettingCopy::Amoled, control).on_press_tx(
            move |s: &mut AppState, tx| {
                app::dispatch(s, &UiAction::SetAmoled(!amoled), tx);
            },
        )
    }

    fn motion_row(&self, index: usize) -> El {
        let colors = self.view.colors;
        self.view
            .row(
                SettingCopy::Animations,
                components::Segmented::new(
                    "appearance-motion",
                    "Animations",
                    &["Off", "On", "System"],
                )
                .selected(Some(index))
                .on_pick(|s: &mut AppState, picked, tx| {
                    let choice = match picked {
                        0 => Some(true),
                        1 => Some(false),
                        _ => None,
                    };
                    app::dispatch(s, &UiAction::SetReduceMotion(choice), tx);
                })
                .build(colors),
            )
            .tip("Off stops animation and On keeps it. System uses your operating system's reduced-motion setting.")
    }

    fn math_row(&self, index: usize) -> El {
        let colors = self.view.colors;
        self.view
            .row(
                SettingCopy::MathSyntax,
                components::Segmented::new(
                    "appearance-math-syntax",
                    "Math syntax",
                    &["LaTeX", "Typst"],
                )
                .selected(Some(index))
                .on_pick(|s: &mut AppState, picked, tx| {
                    let choice = match picked {
                        0 => ranki_model::MathSyntax::Latex,
                        _ => ranki_model::MathSyntax::Typst,
                    };
                    app::dispatch(s, &UiAction::SetMathSyntax(choice), tx);
                })
                .build(colors),
            )
            .tip("LaTeX and Typst are two syntaxes for writing math in notes. Choose the one your notes use.")
    }
}

pub(super) fn appearance_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let theme_index = match state.options.theme {
        ThemeChoice::Light => 0,
        ThemeChoice::Dark => 1,
        ThemeChoice::System => 2,
    };
    let motion_index = match state.options.reduce_motion {
        Some(true) => 0,
        Some(false) => 1,
        None => 2,
    };
    let math_index = match state.options.math_syntax {
        ranki_model::MathSyntax::Latex => 0,
        ranki_model::MathSyntax::Typst => 1,
    };
    let view = SettingsView { colors, compact };
    let card = AppearanceCard { state, view };
    let children = vec![
        components::CardHeader::new(colors, &icons::SUN, "Appearance").build(),
        card.theme_row(theme_index),
        card.amoled_row(),
        card.motion_row(motion_index),
        card.math_row(math_index),
    ];
    view.card(SettingsCardKind::Appearance, children)
}

pub(super) fn study_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let kit = card_kit(state);
    let view = SettingsView { colors, compact };
    let leech_enabled = state.options.study.leech_enabled;
    let leech_control = leech_switch(state, &kit);
    let threshold_control = threshold_control(state, &kit);
    let action_control = action_control(state, colors);
    let rollover_control = rollover_control(state, &kit);
    let children = vec![
        components::CardHeader::new(colors, &icons::BOOK_SETTINGS, "Study")
            .build(),
        subsection(colors, "Leeches"),
        without_border(
            view.row(SettingCopy::MarkLeeches, leech_control)
                .on_press_tx(move |s: &mut AppState, _tx| {
                    set_leech_enabled(s, !leech_enabled);
                }),
        ),
        components::text_field(view.row(
            SettingCopy::LeechThreshold,
            threshold_control,
        )),
        view.row(SettingCopy::LeechAction, action_control)
            .tip("Both add the leech tag. Suspend also stops the card from coming due until you unsuspend it."),
        subsection(colors, "Schedule"),
        without_border(components::text_field(view.row(
            SettingCopy::NextDayStartsAt,
            rollover_control,
        ))),
    ];
    view.card(SettingsCardKind::Study, children)
}

fn leech_switch(state: &AppState, kit: &kit::Kit) -> El {
    let enabled = state.options.study.leech_enabled;
    kit::Switch::new(enabled)
        .label("Mark leeches")
        .hide_label()
        .on_toggle(move |s: &mut AppState| set_leech_enabled(s, !enabled))
        .build(kit)
        .cursor(Cursor::Pointer)
        .key("study-leech")
}

fn threshold_control(state: &AppState, kit: &kit::Kit) -> El {
    let field = kit::NumberField::new(&state.settings.threshold)
        .label("Leech threshold")
        .range(1.0..=f64::from(MAX_LEECH_THRESHOLD))
        .integer()
        .stepper(true)
        .suffix("times")
        .height(BUTTON_HEIGHT)
        .width(Some(STEPPER_WIDTH))
        .on_edit(|s: &mut AppState| &mut s.settings.threshold)
        .on_commit(|s: &mut AppState, _| {
            if let Some(next) = s
                .settings
                .threshold
                .as_i64()
                .and_then(|count| u32::try_from(count).ok())
            {
                set_leech_threshold(s, next);
            }
            let stored = s.settings.leech_threshold;
            s.settings.threshold.set_value(Some(f64::from(stored)));
        })
        .build(kit);
    components::land(field).key("study-threshold")
}

fn action_control(state: &AppState, colors: Palette) -> El {
    let configured = state.settings.leech_action;
    let selected = match configured {
        LeechAction::TagOnly => 0,
        LeechAction::Suspend => 1,
    };
    components::Segmented::new(
        "study-action",
        "Leech action",
        &["Tag only", "Suspend"],
    )
    .selected(Some(selected))
    .on_pick(|s: &mut AppState, index, _tx| {
        let action = if index == 0 {
            LeechAction::TagOnly
        } else {
            LeechAction::Suspend
        };
        set_leech_action(s, action);
    })
    .build(colors)
}

fn rollover_control(state: &AppState, kit: &kit::Kit) -> El {
    let field = kit::NumberField::new(&state.settings.rollover_hour)
        .label("Next day starts at")
        .range(0.0..=23.0)
        .integer()
        .stepper(true)
        .suffix("h")
        .height(BUTTON_HEIGHT)
        .width(Some(STEPPER_WIDTH))
        .on_edit(|s: &mut AppState| &mut s.settings.rollover_hour)
        .on_commit(|s: &mut AppState, _| {
            if let Some(next) = s
                .settings
                .rollover_hour
                .as_i64()
                .and_then(|hour| u8::try_from(hour).ok())
            {
                set_rollover(s, next);
            }
            let stored = s.settings.rollover;
            s.settings.rollover_hour.set_value(Some(f64::from(stored)));
        })
        .build(kit);
    components::land(field).key("study-rollover")
}

pub(super) fn easy_days_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let stored = &state.settings.easy_days_percentages;
    let labels = ["Minimum", "Reduced", "Normal"];
    let full_days = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let day_widths = [90.17, 75.31, 91.95, 79.31, 71.17, 71.17, 78.91];
    let first = easy_labels(&labels, colors, if compact { 72.0 } else { 96.0 });
    let columns = DAYS.iter().enumerate().map(|(day, label)| {
        EasyDayColumn {
            day,
            label,
            full_day: full_days.get(day).copied().unwrap_or(label),
            value: stored.get(day).copied().unwrap_or(1.0),
            width: (!compact)
                .then(|| day_widths.get(day).copied().unwrap_or(60.0)),
            colors,
            labels: &labels,
        }
        .build()
    });
    let table = row()
        .role("table")
        .w_full()
        .min_w(0.0)
        .pad_b(Space::INLINE)
        .items_start()
        .child(first)
        .children(columns);
    let view = SettingsView { colors, compact };
    view.card(
        SettingsCardKind::EasyDays,
        vec![
            components::CardHeader::new(
                colors,
                &icons::CALENDAR_DAYS,
                "Easy days",
            )
            .build(),
            table,
        ],
    )
}

fn easy_labels(labels: &[&'static str], colors: Palette, width: f32) -> El {
    let rows = labels
        .iter()
        .enumerate()
        .map(|(index, label)| easy_label_row(index, label, colors));
    col()
        .w(width)
        .shrink()
        .items_start()
        .child(el().h(28.5).role("columnheader").label("Load"))
        .children(rows)
}

fn easy_label_row(index: usize, label: &'static str, colors: Palette) -> El {
    col()
        .role("rowheader")
        .w_full()
        .h(if index == 2 { 46.5 } else { 47.0 })
        .rim_on(Edge::Top, colors.surface0)
        .border_layout()
        .items_start()
        .justify_center()
        .tip(easy_day_help(index))
        .child(
            text(label)
                .w_full()
                .truncate()
                .help_when_truncated(label)
                .font(text_style(14.0, 500.0))
                .color(muted_ink(colors)),
        )
}

#[derive(Clone, Copy)]
struct EasyDayColumn<'a> {
    day: usize,
    label: &'a str,
    full_day: &'a str,
    value: f32,
    width: Option<f32>,
    colors: Palette,
    labels: &'a [&'a str],
}

impl<'a> EasyDayColumn<'a> {
    fn build(self) -> El {
        let cells = self
            .labels
            .iter()
            .enumerate()
            .map(|(choice, label)| self.cell(choice, label));
        let column = col()
            .key(format!("study-easy-{}", self.day))
            .role("radiogroup")
            .label(self.full_day)
            .focus_group()
            .items_center();
        let sized = if let Some(width) = self.width {
            column.w(width).shrink()
        } else {
            column.grow(1.0).min_w(20.0)
        };
        sized
            .child(
                col()
                    .role("columnheader")
                    .w_full()
                    .min_w(0.0)
                    .h(28.5)
                    .items_center()
                    .justify_center()
                    .child(
                        text(self.label)
                            .w_full()
                            .truncate()
                            .help_when_truncated(self.full_day)
                            .align(Align::Center)
                            .font(text_style(13.0, 600.0))
                            .color(muted_ink(self.colors)),
                    ),
            )
            .children(cells)
    }

    fn cell(self, choice: usize, choice_label: &'a str) -> El {
        let colors = self.colors;
        let day = self.day;
        let tip = format!(
            "{}: {}. {}",
            self.full_day,
            choice_label,
            easy_day_help(choice)
        );
        let label =
            format!("{} {}", self.full_day, choice_label.to_lowercase());
        let selected = easy_day_choice(self.value) == choice;
        let rim = control_border(colors);
        let ring = el()
            .key(format!("study-easy-{}-{choice}", self.day))
            .role("radio")
            .label(label)
            .checked(selected)
            .focusable(true)
            .focus_selected(selected)
            .position_in_set(choice.saturating_add(1), self.labels.len())
            .focus_ring(2.0, 2.0, colors.mauve)
            .cursor(Cursor::Pointer)
            .on_press_tx(move |s: &mut AppState, _tx| {
                study::set_easy_amount(s, day, choice);
            })
            .size(20.0, 20.0)
            .rounded(Rounding::Pill)
            .fill(if selected {
                colors.mauve
            } else {
                colors.mantle
            })
            .rim(if selected { colors.mauve } else { rim })
            .items_center()
            .justify_center();
        let filled = if selected {
            ring.child(
                el().size(16.0, 16.0)
                    .rounded(Rounding::Pill)
                    .fill(colors.crust)
                    .items_center()
                    .justify_center()
                    .child(
                        el().size(10.0, 10.0)
                            .rounded(Rounding::Pill)
                            .fill(colors.mauve),
                    ),
            )
        } else {
            ring
        };
        col()
            .role("cell")
            .w_full()
            .h(if choice == 2 { 46.5 } else { 47.0 })
            .rim_on(Edge::Top, colors.surface0)
            .border_layout()
            .items_center()
            .justify_center()
            .cursor(Cursor::Pointer)
            .tip(tip)
            .on_press_tx(move |s: &mut AppState, _tx| {
                study::set_easy_amount(s, day, choice);
            })
            .child(filled)
    }
}

const fn easy_day_help(choice: usize) -> &'static str {
    match choice {
        0 => "Almost no cards will be due on these days.",
        1 => "Fewer cards will be due on these days.",
        _ => "The usual share of cards becomes due on these days.",
    }
}

fn without_border(el: El) -> El {
    el.rim_on(Edge::None, Color::TRANSPARENT).border_layout()
}
