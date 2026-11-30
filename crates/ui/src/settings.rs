//! Settings screen: appearance, study options, answer keys, easy days, and sync.

pub mod widgets;

mod study;

use ranki_model::{Id, LeechAction};
use rune::tok::TextStyle;
use rune::{
    Align, Color, Cursor, Cx, El, HasPopup, Tx, col, edit_access, el, row, text,
};
use rune_kit as kit;

use study::{
    DAYS, RATINGS, easy_day_choice, selected_preset, set_answer_key,
    set_leech_action, set_leech_enabled, set_leech_threshold, set_rollover,
};
pub use study::{State, refresh};

use crate::{
    ThemeChoice,
    app::{self, State as AppState, UiAction},
    components, icons, sync,
    theme::{
        CONTROL_RADIUS, Palette, SPACE_SECTION, Style, page_padding,
        parse_hex_color, text_style,
    },
};

use widgets::{
    button, card, note, segmented, setting_row, stepper, subsection, switch,
};

impl State {
    #[expect(
        clippy::too_many_lines,
        clippy::unused_self,
        reason = "the screen contract keeps view on State and builds the page in one sequence"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let kit = state.kit();
        let compact = state.width <= 860.0;
        let (page_x, page_top, page_bottom) = page_padding(compact);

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

        let appearance = card(
            colors,
            "settings-appearance",
            "Appearance",
            vec![
                components::card_header(
                    colors,
                    &icons::SUN,
                    "Appearance",
                    None,
                ),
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
                            app::dispatch(
                                s,
                                UiAction::SetReduceMotion(choice),
                                tx,
                            );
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
                            app::dispatch(
                                s,
                                UiAction::SetMathSyntax(choice),
                                tx,
                            );
                        },
                        colors,
                    ),
                    colors,
                ),
            ],
        );

        let study = study_card(state, colors, compact);
        let answer_keys = answer_keys_card(state, colors, compact);
        let easy_days = easy_days_card(state, colors, compact);

        kit::ScrollBar::scroll_bar_styled(
            col()
                .key("settings-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(colors.mantle)
                .scroll(rune::ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .max_w(760.0)
                        .self_center()
                        .px(page_x)
                        .pt(page_top)
                        .pb(page_bottom)
                        .gap(SPACE_SECTION)
                        .child(
                            components::page_title("Settings", colors.text)
                                .role("heading")
                                .level(1)
                                .mb(4.0),
                        )
                        .child(appearance)
                        .child(study)
                        .child(answer_keys)
                        .child(easy_days)
                        .child(sync::view(state, cx)),
                ),
            kit::ScrollBarStyle::from_kit(&kit),
        )
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the study card keeps its controls and handlers in one measured sequence"
)]
fn study_card(state: &AppState, colors: Palette, compact: bool) -> El {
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
fn answer_keys_card(state: &AppState, colors: Palette, compact: bool) -> El {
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
fn easy_days_card(state: &AppState, colors: Palette, compact: bool) -> El {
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::{
        Options,
        app::{self, Launch, State, View},
        sync, theme,
    };

    #[expect(
        clippy::too_many_lines,
        reason = "the test drives a full edit sequence through the runtime"
    )]
    #[test]
    fn editing_an_answer_key_saves_it_immediately() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        let path = dir.path().join("collection.anki2");
        let store = ranki_storage::Collection::create(&path)
            .map_err(|error| error.to_string())?;
        let saved: Arc<Mutex<Vec<Options>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&saved);
        let state = State::launch(Launch {
            store: Box::new(store),
            options: Options::default(),
            save_settings: Arc::new(move |options| {
                sink.lock()
                    .map_err(|error| error.to_string())?
                    .push(options.clone());
                Ok(())
            }),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        let mut rt = Runtime::new(
            state,
            app::view,
            (1280.0, 800.0),
            Env::new(true, 1.0),
        );
        rt.poll = Some(app::poll);
        rt.frame(0.0);
        rt.update(|state, tx| state.goto(View::Settings, tx));
        rt.frame(0.2);

        let answer_rect = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .find(|element| element.label.as_deref() == Some("Again"))
                .map(|element| element.rect)
                .ok_or("no Again answer field")
        };
        let mut rect = answer_rect(&rt)?;
        let mut steps: usize = 0;
        while (rect[1] < 120.0 || rect[1] + rect[3] > 700.0) && steps < 20 {
            rt.wheel(800.0, 400.0, -120.0);
            rt.frame(0.05);
            rect = answer_rect(&rt)?;
            steps = steps.saturating_add(1);
        }
        let x = rect[0] + rect[2] * 0.5;
        let y = rect[1] + rect[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.05);
        rt.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        rt.key(KeyEvent {
            key: Key::Text("q".to_owned()),
            mods: Mods::default(),
        });
        rt.frame(0.2);
        let values = saved.lock().map_err(|error| error.to_string())?;
        assert!(values.iter().any(|options| options.study.again == "q"));
        drop(values);

        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.key(KeyEvent {
            key: Key::Text("z".to_owned()),
            mods: Mods::default(),
        });
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.2);
        assert_eq!(rt.state.settings.answer_fields[0].text, "q");
        assert_eq!(rt.state.options.study.again, "q");

        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        for ch in "ctrl+shift+a".chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
        }
        rt.frame(0.2);
        assert_eq!(rt.state.settings.answer_fields[0].text, "ctrl+shift+a");
        let values = saved.lock().map_err(|error| error.to_string())?;
        assert!(
            values
                .iter()
                .any(|options| options.study.again == "ctrl+shift+a")
        );
        Ok(())
    }
    fn settings_runtime(size: (f32, f32)) -> Result<Runtime<State>, String> {
        let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        let path = dir.path().join("collection.anki2");
        let store = ranki_storage::Collection::create(&path)
            .map_err(|error| error.to_string())?;
        let options = Options {
            theme: crate::ThemeChoice::System,
            reduce_motion: None,
            ..Default::default()
        };
        let mut state = State::launch(Launch {
            store: Box::new(store),
            options,
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        let _ = state.store.set_rollover(0);
        state.settings.rollover = 0;
        let mut rt = Runtime::new(state, app::view, size, Env::new(true, 1.0));
        rt.poll = Some(app::poll);
        rt.frame(0.0);
        rt.update(|state, tx| {
            state.goto(View::Settings, tx);
            sync::seed_signed_in_for_scene(state);
        });
        rt.frame(0.2);
        Ok(rt)
    }

    fn by_key(rt: &Runtime<State>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing element key {key}"))
    }

    fn near(actual: f32, expected: f32, label: &str) {
        assert!(
            (actual - expected).abs() <= 1.0,
            "{label}: expected {expected}, got {actual}"
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        clippy::excessive_nesting,
        reason = "one test asserts the complete measured desktop and phone artboard"
    )]
    fn settings_layout_matches_the_measured_artboard() -> Result<(), String> {
        let rt = settings_runtime((1280.0, 800.0))?;
        let scroll = by_key(&rt, "settings-scroll");
        assert_eq!(scroll.fill.hex(), "#181825ff");
        near(
            scroll.rect[2],
            1280.0 - theme::NAV_WIDTH,
            "desktop scroll width",
        );

        let cards = [
            ("settings-appearance", 102.0, 323.0),
            ("settings-study", 449.0, 562.0),
            ("settings-answer-keys", 1035.0, 206.0),
            ("settings-easy-days", 1265.0, 281.0),
            ("settings-sync", 1570.0, 232.0),
        ];
        let mut previous_bottom = None;
        for (key, y, height) in cards {
            let card = by_key(&rt, key);
            near(card.rect[0], theme::NAV_WIDTH + 176.0, key);
            near(card.rect[1], y, key);
            near(card.rect[2], 696.0, key);
            near(card.rect[3], height, key);
            near(card.radius, 20.0, key);
            assert_eq!(card.fill.hex(), "#1e1e2eff", "{key} fill");
            assert_eq!(
                card.border_color.unwrap().hex(),
                "#313244ff",
                "{key} border"
            );
            if let Some(bottom) = previous_bottom {
                near(card.rect[1] - bottom, 24.0, "card gap");
            }
            previous_bottom = Some(card.rect[1] + card.rect[3]);
        }

        let title = rt
            .elements()
            .into_iter()
            .filter(|element| {
                element.role == "heading"
                    && element.text.as_deref() == Some("Settings")
            })
            .max_by(|left, right| {
                let left_size =
                    left.text_style.as_ref().map_or(0.0, |style| style.size);
                let right_size =
                    right.text_style.as_ref().map_or(0.0, |style| style.size);
                left_size.total_cmp(&right_size)
            })
            .expect("Settings title");
        near(title.text_style.as_ref().unwrap().size, 28.0, "title size");
        near(
            title.text_style.as_ref().unwrap().weight,
            700.0,
            "title weight",
        );
        near(
            title.text_style.as_ref().unwrap().tracking,
            -0.28,
            "title tracking",
        );

        for key in [
            "appearance-theme",
            "appearance-motion",
            "appearance-math-syntax",
            "study-action",
            "study-threshold",
            "study-rollover",
        ] {
            let control = by_key(&rt, key);
            near(control.rect[3], 52.0, key);
            let prefix = format!("{}/", control.path);
            let shell = rt
                .elements()
                .into_iter()
                .find(|element| {
                    element.path.starts_with(&prefix)
                        && (element.radius - 12.0).abs() <= 0.1
                })
                .unwrap_or_else(|| panic!("missing shell for {key}"));
            assert_eq!(shell.fill.hex(), "#181825ff", "{key} fill");
            assert_eq!(
                shell.border_color.unwrap().hex(),
                "#313244ff",
                "{key} border"
            );
        }

        for key in ["study-leech", "sync-auto"] {
            let toggle = by_key(&rt, key);
            near(toggle.rect[2], 52.0, key);
            near(toggle.rect[3], 32.0, key);
            near(toggle.radius, 16.0, key);
        }

        for slot in 0..4 {
            let key = format!("study-answer-{slot}");
            let input = by_key(&rt, &key);
            near(input.rect[3], 56.0, &key);
            near(input.radius, 12.0, &key);
            assert_eq!(input.fill.hex(), "#181825ff", "{key} fill");
        }

        let sign_out = by_key(&rt, "sync-sign-out");
        assert_eq!(sign_out.fill.hex(), "#00000000");
        assert_eq!(sign_out.border_color.unwrap().hex(), "#313244ff");

        let rt = settings_runtime((390.0, 844.0))?;
        let appearance = by_key(&rt, "settings-appearance");
        near(appearance.rect[0], 16.0, "phone card x");
        near(appearance.rect[2], 358.0, "phone card width");
        near(appearance.rect[3], 506.0, "phone appearance height");

        let first = by_key(&rt, "study-answer-0");
        let second = by_key(&rt, "study-answer-1");
        near(first.rect[0], 45.0, "phone answer column 1");
        near(second.rect[0], 201.0, "phone answer column 2");
        near(first.rect[2], 144.0, "phone answer width");
        near(first.rect[3], 56.0, "phone answer height");

        let theme = by_key(&rt, "appearance-theme");
        near(theme.rect[0], 45.0, "phone theme x");
        near(theme.rect[3], 52.0, "phone theme height");
        let sunday = by_key(&rt, "study-easy-6");
        assert!(
            sunday.rect[0] + sunday.rect[2] <= 390.0,
            "all seven easy-day columns must fit on phone"
        );

        Ok(())
    }

    #[test]
    fn easy_days_fits_without_a_scroll_bar() -> Result<(), String> {
        for width in [320.0, 390.0, 700.0, 794.0, 860.0, 861.0, 1280.0] {
            assert_easy_days_fit(width)?;
        }
        Ok(())
    }

    fn assert_easy_days_fit(width: f32) -> Result<(), String> {
        let rt = settings_runtime((width, 844.0))?;
        assert!(
            rt.elements().iter().all(|element| {
                element.key.as_deref() != Some("scroll-bar")
                    || !element.path.contains("settings-easy-days")
            }),
            "easy days still has a scroll bar at {width}px"
        );

        let card = by_key(&rt, "settings-easy-days");
        let table = rt
            .elements()
            .into_iter()
            .find(|element| element.role == "table")
            .ok_or("missing easy-days table")?;
        near(table.rect[2], card.rect[2] - 58.0, "table width");
        near(table.rect[0], card.rect[0] + 29.0, "table x");
        for day in 0..super::study::DAYS.len() {
            let column = by_key(&rt, &format!("study-easy-{day}"));
            assert!(
                column.rect[0] >= table.rect[0] - 1.0
                    && column.rect[0] + column.rect[2]
                        <= table.rect[0] + table.rect[2] + 1.0,
                "day {day} falls outside the table at {width}px"
            );
        }
        Ok(())
    }
}
