//! Settings cards: appearance, study, answer keys, and easy days.

use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::LeechAction;
use rune::tok::TextStyle;
use rune::{Align, Color, Cursor, El, Tx, col, edit_access, el, row, text};
use rune_kit as kit;

use crate::{
    ThemeChoice,
    app::{self, State as AppState, UiAction},
    components, icons,
    theme::{
        self, BUTTON_HEIGHT, Bordered, Edge, Palette, Rounding, control_border,
        muted_ink, text_style,
    },
};

use super::study::{
    self, DAYS, MAX_LEECH_THRESHOLD, SHORTCUTS, Shortcut, easy_day_choice,
    set_leech_action, set_leech_enabled, set_leech_threshold, set_rollover,
    set_shortcut,
};
use super::widgets::{
    STEPPER_WIDTH, card, card_kit, note, setting_row, subsection,
};

/// The appearance card.
#[expect(
    clippy::too_many_lines,
    reason = "the appearance card lists its three rows in one sequence"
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

    card(
        colors,
        "settings-appearance",
        "Appearance",
        vec![
            components::card_header(colors, &icons::SUN, "Appearance", None),
            setting_row(
                compact,
                "Theme",
                None,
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
                .build(colors, theme::spring(state.animations()))
                .help("Light, dark, or whatever appearance the system uses."),
                colors,
            ),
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
                .build(colors, theme::spring(state.animations())),
                colors,
            ),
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
                .build(colors, theme::spring(state.animations())),
                colors,
            ),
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

    let threshold_control = kit::NumberField::new(&state.settings.threshold)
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
        .build(&kit)
        .key("study-threshold");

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
    .build(colors, theme::spring(state.animations()));

    let rollover_control = kit::NumberField::new(&state.settings.rollover_hour)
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
        .build(&kit)
        .key("study-rollover");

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
            )),
            setting_row(
                compact,
                "Leech threshold",
                Some(
                    "Again presses on a review card before it counts as a leech.",
                ),
                threshold_control,
                colors,
            ),
            setting_row(
                compact,
                "Leech action",
                Some("What happens when a card becomes a leech."),
                action_control,
                colors,
            ),
            subsection(colors, "Schedule"),
            without_border(setting_row(
                compact,
                "Next day starts at",
                Some(
                    "Hours past midnight. Reviews done before this hour count toward the previous day.",
                ),
                rollover_control,
                colors,
            )),
        ],
    )
}

pub(super) fn answer_keys_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let mut keys = if compact {
        col().w_full().equal_columns(2)
    } else {
        col().w_full().equal_columns(4)
    };
    keys = keys
        .gap_by(Space::RELATED)
        .pad_t(Space::GROUP)
        .pad_b(Space::INLINE);

    let dots = [
        colors.red,
        colors.peach,
        colors.green,
        colors.blue,
        colors.teal,
        colors.overlay,
    ];
    for (shortcut, dot_color) in SHORTCUTS.into_iter().zip(dots) {
        keys = keys.child(key_field(state, colors, shortcut, dot_color));
    }

    card(
        colors,
        "settings-answer-keys",
        "Answer keys",
        vec![
            components::card_header(
                colors,
                &icons::KEYBOARD,
                "Answer keys",
                None,
            ),
            keys,
            note(
                "Uses Anki’s QKeySequence format. Leave a field empty to disable that key.",
                colors,
                8.0,
            ),
        ],
    )
}

/// One shortcut's label, key capture field, and focus shell.
#[expect(
    clippy::too_many_arguments,
    reason = "a field needs the state, its palette, its shortcut and its dot"
)]
fn key_field(
    state: &AppState,
    colors: Palette,
    shortcut: Shortcut,
    dot_color: Color,
) -> El {
    let kit = card_kit(state);
    let slot = shortcut.slot();
    let label = shortcut.label();
    let input_key = format!("study-answer-{slot}-input");
    let focus_key = input_key.clone();
    let editor = rune::text_input(
        study::key_field(state, slot),
        TextStyle::new(22.0, 500.0).mono().lh(28.0),
    )
    .single_line()
    .focusable(true)
    .key(input_key)
    .on_press_tx(move |_: &mut AppState, tx: &mut Tx| {
        tx.focus(focus_key.clone(), true);
    })
    .label(label)
    .align(Align::Center)
    .color(colors.text)
    .placeholder("", colors.overlay)
    .caret(colors.mauve, kit.selection())
    .on_edit(edit_access(move |s: &mut AppState| {
        study::key_field_mut(s, slot)
    }))
    .on_input_change(move |s: &mut AppState, _tx| {
        let key = study::key_field(s, slot).text.clone();
        set_shortcut(s, shortcut, &key);
    })
    .on_submit(move |s: &mut AppState, _tx| {
        let key = study::key_field(s, slot).text.clone();
        study::commit_shortcut(s, shortcut, &key);
    })
    .on_focus_change(move |s: &mut AppState, focused, _tx| {
        if focused {
            return;
        }
        let key = study::key_field(s, slot).text.clone();
        study::commit_shortcut(s, shortcut, &key);
    })
    .grow(1.0)
    .h(56.0)
    .center_y()
    .align_y(Align::Center)
    .margin_t(Space::INLINE)
    .shrink()
    .min_w(0.0);
    let input = el()
        .key(format!("study-answer-{slot}"))
        .w_full()
        .h(56.0)
        .fill(colors.mantle)
        .rounded(Rounding::Control)
        .rim(control_border(colors))
        .border_layout()
        .focus_within_ring(2.0, 2.0, colors.mauve)
        .center_y()
        .child(editor);

    col()
        .gap_by(Space::GROUP)
        .help(shortcut.help())
        .child(
            row()
                .items_center()
                .gap_by(Space::GROUP)
                .child(components::status_dot(dot_color, 0.0))
                .child(
                    text(label)
                        .font(text_style(13.0, 500.0))
                        .color(muted_ink(colors)),
                ),
        )
        .child(input)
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
    let kit = card_kit(state);
    let stored = &state.settings.easy_days_percentages;
    let balancing = state.settings.load_balancer_enabled;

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
        .pad_r(Space::RELATED)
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
                    .help(easy_day_help(full_day, choice))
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
            without_border(setting_row(
                compact,
                "Load balancing",
                Some("Spread reviews across the days near their interval."),
                kit::Switch::new(balancing)
                    .label("Load balancing")
                    .hide_label()
                    .on_toggle(move |s: &mut AppState| {
                        study::set_load_balancing(s, !balancing);
                    })
                    .build(&kit)
                    .cursor(Cursor::Pointer)
                    .key("study-load-balancing"),
                colors,
            )),
            note(
                "Choose how many reviews Anki schedules on each day.",
                colors,
                0.0,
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

/// What one easy-day level asks of a weekday.
fn easy_day_help(day: &str, choice: usize) -> String {
    match choice {
        0 => format!("{day}: as few reviews as the scheduler can give it."),
        1 => format!("{day}: some reviews moved to the days around it."),
        _ => format!("{day}: the usual load of reviews."),
    }
}

fn without_border(el: El) -> El {
    el.rim_on(Edge::None, Color::TRANSPARENT).border_layout()
}
