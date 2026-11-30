//! Settings cards: appearance, study, answer keys, and easy days.

use ranki_model::{Id, LeechAction};
use rune::tok::TextStyle;
use rune::{
    Align, Color, Cursor, El, HasPopup, Tx, col, edit_access, el, row, text,
};

use crate::{
    ThemeChoice,
    app::{self, State as AppState, UiAction},
    components, icons,
    theme::{CONTROL_RADIUS, Palette, Style, parse_hex_color, text_style},
};

use super::study::{
    self, DAYS, RATINGS, easy_day_choice, selected_preset, set_answer_key,
    set_leech_action, set_leech_enabled, set_leech_threshold, set_rollover,
};
use super::widgets::{
    button, card, note, segmented, setting_row, stepper, subsection, switch,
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
                segmented(
                    "appearance-theme",
                    "Theme",
                    &["Light", "Dark", "System"],
                    Some(theme_index),
                    |s: &mut AppState, index, tx| {
                        let choice = match index {
                            0 => ThemeChoice::Light,
                            1 => ThemeChoice::Dark,
                            _ => ThemeChoice::System,
                        };
                        app::dispatch(s, UiAction::SetTheme(choice), tx);
                    },
                    colors,
                ),
                colors,
            ),
            setting_row(
                compact,
                "Reduce motion",
                Some("Limit animations in the reviewer and menus."),
                segmented(
                    "appearance-motion",
                    "Reduce motion",
                    &["Reduce", "Full", "System"],
                    Some(motion_index),
                    |s: &mut AppState, index, tx| {
                        let choice = match index {
                            0 => Some(true),
                            1 => Some(false),
                            _ => None,
                        };
                        app::dispatch(s, UiAction::SetReduceMotion(choice), tx);
                    },
                    colors,
                ),
                colors,
            ),
            setting_row(
                compact,
                "Math syntax",
                Some(
                    "How math is written in note fields. Anki always stores LaTeX.",
                ),
                segmented(
                    "appearance-math-syntax",
                    "Math syntax",
                    &["LaTeX", "Typst"],
                    Some(math_index),
                    |s: &mut AppState, index, tx| {
                        let choice = match index {
                            0 => ranki_model::MathSyntax::Latex,
                            _ => ranki_model::MathSyntax::Typst,
                        };
                        app::dispatch(s, UiAction::SetMathSyntax(choice), tx);
                    },
                    colors,
                ),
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
    let style = Style::new(colors, state.theme());
    let selected = selected_preset(state);
    let preset_name =
        selected.map_or("Default", |candidate| candidate.name.as_str());

    let ids = state
        .settings
        .presets
        .iter()
        .map(|candidate| candidate.id)
        .collect::<Vec<Id>>();
    let choice = ids
        .iter()
        .position(|id| Some(*id) == state.settings.preset_id);
    let next = move |s: &mut AppState, _tx: &mut Tx| {
        if ids.is_empty() {
            return;
        }
        let index = choice.map_or(0, |index| {
            let next = index.saturating_add(1);
            next.checked_rem(ids.len()).unwrap_or(0)
        });
        study::select_preset_at(s, &ids, index);
    };
    let preset_control = col()
        .key("study-preset")
        .role("group")
        .label("Options preset")
        .child(
            button(
                "study-preset-select",
                preset_name.to_owned(),
                components::ButtonTone::Neutral,
                style,
                Some(components::icon(&icons::CHEVRON_DOWN, 16.0, colors.text)),
                Some(200.0),
                next,
            )
            .has_popup(HasPopup::Listbox),
        );

    let leech_enabled = state.options.study.leech_enabled;
    let leech_control = switch(
        "study-leech",
        "Mark leeches",
        leech_enabled,
        move |s, _tx| set_leech_enabled(s, !leech_enabled),
        colors,
    );

    let threshold = selected.map_or(8, |candidate| candidate.leech_threshold);
    let threshold_control = stepper(
        "study-threshold",
        threshold.to_string(),
        "times",
        "Decrease leech threshold",
        "Increase leech threshold",
        move |s| set_leech_threshold(s, threshold.saturating_sub(1)),
        move |s| set_leech_threshold(s, threshold.saturating_add(1)),
        colors,
    );

    let configured_action = selected
        .map_or(LeechAction::TagOnly, |candidate| candidate.leech_action);
    let action_control = segmented(
        "study-action",
        "Leech action",
        &["Tag only", "Suspend"],
        Some(match configured_action {
            LeechAction::TagOnly => 0,
            LeechAction::Suspend => 1,
        }),
        |s: &mut AppState, index, _tx| {
            let action = if index == 0 {
                LeechAction::TagOnly
            } else {
                LeechAction::Suspend
            };
            set_leech_action(s, action);
        },
        colors,
    );

    let rollover = state.settings.rollover;
    let rollover_control = stepper(
        "study-rollover",
        rollover.to_string(),
        "h",
        "Decrease hours",
        "Increase hours",
        move |s| set_rollover(s, rollover.saturating_sub(1)),
        move |s| set_rollover(s, rollover.saturating_add(1)),
        colors,
    );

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
            setting_row(
                compact,
                "Options preset",
                Some("Applies to the deck you are studying."),
                preset_control,
                colors,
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

#[expect(
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "the answer-key card is one measured grid with four editors"
)]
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
    keys = keys.gap(12.0).pt(6.0).pb(4.0);

    for (slot, ((rating, label), dot_color)) in RATINGS
        .into_iter()
        .zip([colors.red, colors.peach, colors.green, colors.blue])
        .enumerate()
    {
        let kit = state.kit();
        let input_key = format!("study-answer-{slot}-input");
        let focus_key = input_key.clone();
        let editor = rune::text_input(
            study::answer_field(state, slot),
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
            study::answer_field_mut(s, slot)
        }))
        .on_input_change(move |s: &mut AppState, _tx| {
            let key = study::answer_field(s, slot).text.clone();
            set_answer_key(s, rating, &key);
        })
        .on_submit(move |s: &mut AppState, _tx| {
            let key = study::answer_field(s, slot).text.clone();
            study::commit_answer_key(s, rating, &key);
        })
        .on_focus_change(move |s: &mut AppState, focused, _tx| {
            if focused {
                return;
            }
            let key = study::answer_field(s, slot).text.clone();
            study::commit_answer_key(s, rating, &key);
        })
        .grow(1.0)
        .h(56.0)
        .center_y()
        .align_y(Align::Center)
        .mt(3.0)
        .shrink()
        .min_w(0.0);
        let input = el()
            .key(format!("study-answer-{slot}"))
            .w_full()
            .h(56.0)
            .fill(colors.mantle)
            .radius(CONTROL_RADIUS)
            .border_sides([1.0, 1.0, 3.0, 1.0], colors.surface0)
            .border_layout()
            .focus_within_ring(2.0, 2.0, colors.mauve)
            .center_y()
            .child(editor);

        keys = keys.child(
            col()
                .gap(8.0)
                .child(
                    row()
                        .items_center()
                        .gap(8.0)
                        .child(components::status_dot(dot_color, 0.0))
                        .child(
                            text(label)
                                .font(text_style(13.0, 500.0))
                                .color(colors.subtext),
                        ),
                )
                .child(input),
        );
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
    let default_days = [1.0_f32; 7];
    let stored = selected_preset(state)
        .map_or(&default_days[..], |candidate| {
            candidate.easy_days_percentages.as_slice()
        });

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
        .pr(12.0)
        .items_start()
        .child(el().h(28.5).role("columnheader").label("Load"));
    for (index, label) in labels.into_iter().enumerate() {
        first = first.child(
            col()
                .role("rowheader")
                .w_full()
                .h(if index == 2 { 46.5 } else { 47.0 })
                .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
                .border_layout()
                .items_start()
                .justify_center()
                .child(
                    text(label)
                        .font(text_style(14.0, 500.0))
                        .color(colors.subtext),
                ),
        );
    }

    let mut table = row()
        .role("table")
        .w_full()
        .min_w(0.0)
        .pb(4.0)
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
                            .color(colors.subtext),
                    ),
            );

        for (choice, choice_label) in labels.into_iter().enumerate() {
            column = column.child(
                col()
                    .role("cell")
                    .w_full()
                    .h(if choice == 2 { 46.5 } else { 47.0 })
                    .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
                    .border_layout()
                    .items_center()
                    .justify_center()
                    .cursor(Cursor::Pointer)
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
            note(
                "Choose how many reviews Anki should schedule on each weekday. Used together with load balancing.",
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
    let rim = parse_hex_color("#7c7c7d").unwrap_or(colors.surface1);
    let ring_color = parse_hex_color("#3b3b3b").unwrap_or(colors.crust);
    let white = parse_hex_color("#ffffff").unwrap_or(colors.text);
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
        .radius(10.0)
        .fill(if selected { colors.mauve } else { white })
        .border(
            if selected { 0.0 } else { 1.0 },
            if selected { colors.mauve } else { rim },
        )
        .items_center()
        .justify_center();
    if selected {
        ring.child(
            el().size(16.0, 16.0)
                .radius(8.0)
                .fill(ring_color)
                .items_center()
                .justify_center()
                .child(el().size(10.0, 10.0).radius(5.0).fill(colors.mauve)),
        )
    } else {
        ring
    }
}

fn without_border(el: El) -> El {
    el.border_sides([0.0, 0.0, 0.0, 0.0], Color::TRANSPARENT)
        .border_layout()
}
