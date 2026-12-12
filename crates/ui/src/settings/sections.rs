//! Settings cards: appearance, study, easy days, backup, and sync.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::LeechAction;
use rune::{Color, Cursor, El, Tx, col, el, row, text};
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
use super::widgets::{STEPPER_WIDTH, card, card_kit, setting_row, subsection};

/// The appearance card.
#[expect(
    clippy::too_many_lines,
    reason = "the appearance card lists its four rows in one sequence"
)]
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
    let kit = card_kit(state);
    let amoled = state.options.amoled;
    let amoled_control = kit::Switch::new(amoled)
        .label("AMOLED")
        .hide_label()
        .on_toggle_tx(move |s: &mut AppState, tx| {
            app::dispatch(s, UiAction::SetAmoled(!amoled), tx);
        })
        .build(&kit)
        .cursor(Cursor::Pointer)
        .key("appearance-amoled");
    card(
        colors,
        "settings-appearance",
        "Appearance",
        vec![
            components::card_header(colors, &icons::SUN, "Appearance", None),
            setting_row(
                compact,
                "Theme",
                Some("Change the appearance of the app."),
                components::Segmented::new(
                    "appearance-theme",
                    "Theme",
                    &["Light", "Dark", "System"],
                    Some(theme_index),
                )
                .on_pick(|s: &mut AppState, index, tx| {
                    let choice = match index {
                        0 => ThemeChoice::Light,
                        1 => ThemeChoice::Dark,
                        _ => ThemeChoice::System,
                    };
                    app::dispatch(s, UiAction::SetTheme(choice), tx);
                })
                .build(colors),
                colors,
            ).tip("Light and Dark pin the appearance. System matches your operating system's light or dark setting."),
            setting_row(
                compact,
                "AMOLED",
                Some(
                    "Use a pure black background in the dark theme, for OLED screens.",
                ),
                amoled_control,
                colors,
            )
            .on_press_tx(move |s: &mut AppState, tx| {
                app::dispatch(s, UiAction::SetAmoled(!amoled), tx);
            }),
            setting_row(
                compact,
                "Animations",
                Some("How the app animates."),
                components::Segmented::new(
                    "appearance-motion",
                    "Animations",
                    &["Off", "On", "System"],
                    Some(motion_index),
                )
                .on_pick(|s: &mut AppState, index, tx| {
                    let choice = match index {
                        0 => Some(true),
                        1 => Some(false),
                        _ => None,
                    };
                    app::dispatch(s, UiAction::SetReduceMotion(choice), tx);
                })
                .build(colors),
                colors,
            ).tip("Off stops animation and On keeps it. System uses your operating system's reduced-motion setting."),
            setting_row(
                compact,
                "Math syntax",
                Some("How math is written in note fields."),
                components::Segmented::new(
                    "appearance-math-syntax",
                    "Math syntax",
                    &["LaTeX", "Typst"],
                    Some(math_index),
                )
                .on_pick(|s: &mut AppState, index, tx| {
                    let choice = match index {
                        0 => ranki_model::MathSyntax::Latex,
                        _ => ranki_model::MathSyntax::Typst,
                    };
                    app::dispatch(s, UiAction::SetMathSyntax(choice), tx);
                })
                .build(colors),
                colors,
            ).tip("LaTeX and Typst are two syntaxes for writing math in notes. Choose the one your notes use."),
        ],
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "the study card keeps its controls and handlers in one measured sequence"
)]
pub(super) fn study_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let kit = card_kit(state);
    let leech_enabled = state.options.study.leech_enabled;
    let leech_control = kit::Switch::new(leech_enabled)
        .label("Mark leeches")
        .hide_label()
        .on_toggle(move |s: &mut AppState| set_leech_enabled(s, !leech_enabled))
        .build(&kit)
        .cursor(Cursor::Pointer)
        .key("study-leech");

    let threshold_field = kit::NumberField::new(&state.settings.threshold)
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
        .build(&kit);
    let threshold_control =
        components::land(threshold_field).key("study-threshold");

    let configured_action = state.settings.leech_action;
    let action_control = components::Segmented::new(
        "study-action",
        "Leech action",
        &["Tag only", "Suspend"],
        Some(match configured_action {
            LeechAction::TagOnly => 0,
            LeechAction::Suspend => 1,
        }),
    )
    .on_pick(|s: &mut AppState, index, _tx| {
        let action = if index == 0 {
            LeechAction::TagOnly
        } else {
            LeechAction::Suspend
        };
        set_leech_action(s, action);
    })
    .build(colors);

    let rollover_field = kit::NumberField::new(&state.settings.rollover_hour)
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
        .build(&kit);
    let rollover_control =
        components::land(rollover_field).key("study-rollover");

    card(
        colors,
        "settings-study",
        "Study",
        vec![
            components::card_header(
                colors,
                &icons::BOOK_SETTINGS,
                "Study",
                None,
            ),
            subsection(colors, "Leeches"),
            without_border(setting_row(
                compact,
                "Mark leeches",
                Some("Flag cards you keep forgetting."),
                leech_control,
                colors,
            ).on_press_tx(move |s: &mut AppState, _tx| {
                set_leech_enabled(s, !leech_enabled);
            })),
            components::text_field(setting_row(
                compact,
                "Leech threshold",
                Some(
                    "Again presses on a review card before it counts as a leech.",
                ),
                threshold_control,
                colors,
            )),
            setting_row(
                compact,
                "Leech action",
                Some("What happens when a card becomes a leech."),
                action_control,
                colors,
            ).tip("Both add the leech tag. Suspend also stops the card from coming due until you unsuspend it."),
            subsection(colors, "Schedule"),
            without_border(components::text_field(setting_row(
                compact,
                "Next day starts at",
                Some(
                    "Hours past midnight. Reviews done before this hour count toward the previous day.",
                ),
                rollover_control,
                colors,
            ))),
        ],
    )
}

#[expect(
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "the easy-days table is one measured grid with per-cell handlers"
)]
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
    let compact_table_width = (state.width - 92.0).max(0.0);
    let compact_day_width = (compact_table_width - 96.0) / 7.0;
    let day_widths = if compact {
        [compact_day_width; 7]
    } else {
        [90.17, 75.31, 91.95, 79.31, 71.17, 71.17, 78.91]
    };

    let mut first = col()
        .w(96.0)
        .shrink()
        .items_start()
        .child(el().h(28.5).role("columnheader").label("Load"));
    for (index, label) in labels.into_iter().enumerate() {
        first = first.child(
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
                        .font(text_style(14.0, 500.0))
                        .color(muted_ink(colors)),
                ),
        );
    }

    let mut table = row()
        .role("table")
        .w_full()
        .min_w(0.0)
        .pad_b(Space::INLINE)
        .items_start()
        .child(first);
    for (day, label) in DAYS.into_iter().enumerate() {
        let value = stored.get(day).copied().unwrap_or(1.0);
        let full_day = full_days.get(day).copied().unwrap_or(label);
        let mut column = col()
            .key(format!("study-easy-{day}"))
            .role("radiogroup")
            .label(label)
            .focus_group()
            .w(day_widths.get(day).copied().unwrap_or(60.0))
            .shrink()
            .items_center()
            .child(
                col()
                    .role("columnheader")
                    .h(28.5)
                    .items_center()
                    .justify_center()
                    .child(
                        text(label)
                            .font(text_style(13.0, 600.0))
                            .color(muted_ink(colors)),
                    ),
            );

        for (choice, choice_label) in labels.into_iter().enumerate() {
            column = column.child(
                col()
                    .role("cell")
                    .w_full()
                    .h(if choice == 2 { 46.5 } else { 47.0 })
                    .rim_on(Edge::Top, colors.surface0)
                    .border_layout()
                    .items_center()
                    .justify_center()
                    .cursor(Cursor::Pointer)
                    .tip(format!(
                        "{full_day}: {}. {}",
                        choice_label,
                        easy_day_help(choice)
                    ))
                    .on_press_tx(move |s: &mut AppState, _tx| {
                        study::set_easy_amount(s, day, choice);
                    })
                    .child(radio(
                        format!("study-easy-{day}-{choice}"),
                        format!("{full_day} {}", choice_label.to_lowercase()),
                        easy_day_choice(value) == choice,
                        move |s: &mut AppState, _tx| {
                            study::set_easy_amount(s, day, choice);
                        },
                        choice.saturating_add(1),
                        labels.len(),
                        colors,
                    )),
            );
        }
        table = table.child(column);
    }

    card(
        colors,
        "settings-easy-days",
        "Easy days",
        vec![
            components::card_header(
                colors,
                &icons::CALENDAR_DAYS,
                "Easy days",
                None,
            ),
            table,
        ],
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a radio is its key, name, state, group position, and handler"
)]
fn radio(
    key: String,
    label: String,
    selected: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + Clone + 'static,
    position: usize,
    size: usize,
    colors: Palette,
) -> El {
    let rim = control_border(colors);
    let ring = el()
        .key(key)
        .role("radio")
        .label(label)
        .checked(selected)
        .focusable(true)
        .focus_selected(selected)
        .position_in_set(position, size)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(Cursor::Pointer)
        .on_press_tx(on_press)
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
    if selected {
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
    }
}

/// What one easy-day level does to the days on it.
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
