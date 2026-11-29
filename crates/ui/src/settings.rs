//! Settings screen: appearance, study options, and `AnkiWeb` sync.

mod study;

use ranki_model::{Id, LeechAction};
use rune::tok::TextStyle;
use rune::{Cx, El, Tx, col, edit_access, el, row, text};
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
        self, PAGE_X, PAGE_Y, Palette, SPACE_BLOCK, SPACE_GROUP, SPACE_INLINE,
        SPACE_RELATED, SPACE_SECTION, Style,
    },
};

impl State {
    #[expect(
        clippy::unused_self,
        clippy::too_many_lines,
        reason = "the screen contract keeps view on State and builds the page in one sequence"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let mut kit = state.kit();
        kit.metrics.segmented = Some(kit::SegmentedMetrics {
            height: 44.0,
            padding_x: 12.0,
            radius: 12.0,
            inset: 4.0,
            gap: 4.0,
        });
        let mobile = theme::is_mobile_width(state.width);
        let theme_index = match state.options.theme {
            ThemeChoice::Light => 0,
            ThemeChoice::Dark => 1,
            ThemeChoice::System => 2,
        };
        let theme_control = kit::SegmentedControl::new(
            &["Light", "Dark", "System"],
            Some(theme_index),
        )
        .label("Theme")
        .width(None)
        .on_pick(|s: &mut AppState, index, tx| {
            let choice = match index {
                0 => ThemeChoice::Light,
                1 => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            };
            app::dispatch(s, UiAction::SetTheme(choice), tx);
        })
        .build(&kit);
        let motion_index = match state.options.reduce_motion {
            Some(true) => 0,
            Some(false) => 1,
            None => 2,
        };
        let motion_control = kit::SegmentedControl::new(
            &["Reduce", "Full", "System"],
            Some(motion_index),
        )
        .label("Reduce motion")
        .width(None)
        .on_pick(|s: &mut AppState, index, tx| {
            let choice = match index {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            };
            app::dispatch(s, UiAction::SetReduceMotion(choice), tx);
        })
        .build(&kit);
        let appearance = components::panel(colors)
            .child(
                row()
                    .items_center()
                    .gap(SPACE_RELATED)
                    .child(components::icon(
                        &icons::SETTINGS,
                        18.0,
                        colors.mauve,
                    ))
                    .child(
                        text("Appearance")
                            .font(TextStyle::new(18.0, 700.0))
                            .color(colors.text),
                    ),
            )
            .child(setting_row(mobile, "Theme", theme_control, colors))
            .child(setting_row(
                mobile,
                "Reduce motion",
                motion_control,
                colors,
            ));

        kit::ScrollBar::scroll_bar(
            col()
                .key("settings-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(colors.base)
                .gap(SPACE_SECTION)
                .px(PAGE_X)
                .py(PAGE_Y)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text("Settings")
                        .font(TextStyle::new(32.0, 700.0))
                        .color(colors.text),
                )
                .child(appearance)
                .child(study_panel(state, &kit, mobile))
                .child(sync::view(state, cx)),
            &kit,
        )
    }
}

fn study_panel(state: &AppState, kit: &kit::Kit, mobile: bool) -> El {
    let colors = state.colors();
    let ui = &state.settings;
    let selected = selected_preset(state);
    let preset_name =
        selected.map_or("Default", |candidate| candidate.name.as_str());
    let preset_control = if ui.presets.len() > 1 {
        let labels = ui
            .presets
            .iter()
            .map(|candidate| candidate.name.clone())
            .collect::<Vec<_>>();
        let ids = ui
            .presets
            .iter()
            .map(|candidate| candidate.id)
            .collect::<Vec<Id>>();
        let choice = ids.iter().position(|id| Some(*id) == ui.preset_id);
        segmented(
            "study-preset",
            "Options preset",
            &labels,
            choice,
            kit,
            move |s, index, _tx| study::select_preset_at(s, &ids, index),
        )
    } else {
        text(preset_name.to_owned())
            .font(TextStyle::new(13.0, 400.0))
            .color(colors.text)
    };

    components::panel(colors)
        .child(
            row()
                .items_center()
                .gap(SPACE_RELATED)
                .child(components::icon(&icons::BOOK, 18.0, colors.mauve))
                .child(
                    text("Study")
                        .font(TextStyle::new(18.0, 700.0))
                        .color(colors.text),
                ),
        )
        .child(setting_row(
            mobile,
            "Options preset",
            preset_control,
            colors,
        ))
        .child(leech_options(state, kit, mobile))
        .child(answer_keys(state, kit, mobile))
        .child(easy_day_panel(state, kit, mobile))
}

/// Leech marking, threshold, action, and the day rollover hour.
fn leech_options(state: &AppState, kit: &kit::Kit, mobile: bool) -> El {
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let selected = selected_preset(state);
    let leech_enabled = state.options.study.leech_enabled;
    let leech_control = segmented(
        "study-leech",
        "Mark leeches",
        &["On", "Off"],
        Some(usize::from(!leech_enabled)),
        kit,
        |s, index, _tx| set_leech_enabled(s, index == 0),
    );

    let threshold = selected.map_or(8, |candidate| candidate.leech_threshold);
    let threshold_control = stepper(
        "study-threshold",
        threshold.to_string(),
        style,
        move |s| set_leech_threshold(s, threshold.saturating_sub(1)),
        move |s| set_leech_threshold(s, threshold.saturating_add(1)),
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
        kit,
        |s, index, _tx| {
            let action = if index == 0 {
                LeechAction::TagOnly
            } else {
                LeechAction::Suspend
            };
            set_leech_action(s, action);
        },
    );

    let rollover = state.settings.rollover;
    let rollover_control = stepper(
        "study-rollover",
        rollover.to_string(),
        style,
        move |s| set_rollover(s, rollover.saturating_sub(1)),
        move |s| set_rollover(s, rollover.saturating_add(1)),
    );

    col()
        .gap(SPACE_BLOCK)
        .child(setting_row(mobile, "Mark leeches", leech_control, colors))
        .child(
            col()
                .gap(SPACE_INLINE)
                .child(setting_row(
                    mobile,
                    "Leech threshold",
                    threshold_control,
                    colors,
                ))
                .child(caption(
                    "Again presses on a review card",
                    colors,
                    mobile,
                )),
        )
        .child(setting_row(mobile, "Leech action", action_control, colors))
        .child(
            col()
                .gap(SPACE_INLINE)
                .child(setting_row(
                    mobile,
                    "Next day starts at",
                    rollover_control,
                    colors,
                ))
                .child(caption("hours past midnight", colors, mobile)),
        )
}

/// One editable answer key per review rating.
fn answer_keys(state: &AppState, kit: &kit::Kit, mobile: bool) -> El {
    let colors = state.colors();
    let mut rows = col().gap(SPACE_GROUP);
    for (slot, (rating, label)) in RATINGS.into_iter().enumerate() {
        let input = kit::TextInput::new(study::answer_field(state, slot))
            .label(label)
            .placeholder(label)
            .width(None)
            .on_edit(edit_access(move |s: &mut AppState| {
                study::answer_field_mut(s, slot)
            }))
            .on_change(move |s: &mut AppState, _tx| {
                let key = study::answer_field(s, slot).text.clone();
                set_answer_key(s, rating, &key);
            })
            .on_submit(move |s: &mut AppState, _tx| {
                let key = study::answer_field(s, slot).text.clone();
                study::commit_answer_key(s, rating, &key);
            })
            .on_blur(move |s: &mut AppState, _tx| {
                let key = study::answer_field(s, slot).text.clone();
                study::commit_answer_key(s, rating, &key);
            })
            .build(kit)
            .key(format!("study-answer-{slot}"))
            .grow(1.0)
            .min_w(0.0);
        rows = rows.child(
            row()
                .items_center()
                .gap(SPACE_GROUP)
                .child(
                    text(label)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(colors.subtext)
                        .w(52.0),
                )
                .child(input),
        );
    }
    col()
        .gap(SPACE_GROUP)
        .child(section_title("Answer keys", colors))
        .child(rows)
        .child(caption(
            "Anki QKeySequence: one key with optional modifiers. Empty disables the key.",
            colors,
            mobile,
        ))
}

/// One Minimum/Reduced/Normal choice for each weekday.
fn easy_day_panel(state: &AppState, kit: &kit::Kit, mobile: bool) -> El {
    let colors = state.colors();
    let default_days = [1.0_f32; 7];
    let stored = selected_preset(state)
        .map_or(&default_days[..], |candidate| {
            candidate.easy_days_percentages.as_slice()
        });
    let mut rows = col().gap(SPACE_GROUP);
    for (day, label) in DAYS.into_iter().enumerate() {
        let value = stored.get(day).copied().unwrap_or(1.0);
        let choice = easy_day_choice(value);
        let labels = ["Minimum", "Reduced", "Normal"];
        rows = rows.child(setting_row(
            mobile,
            label,
            segmented(
                &format!("study-easy-{day}"),
                label,
                &labels,
                Some(choice),
                kit,
                move |s, index, _tx| study::set_easy_amount(s, day, index),
            ),
            colors,
        ));
    }
    col()
        .gap(SPACE_GROUP)
        .child(section_title("Easy days", colors))
        .child(rows)
        .child(caption(
            "Anki uses these with load balancing.",
            colors,
            mobile,
        ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the key, accessible name, choices and handler define one control"
)]
fn segmented(
    key: &str,
    label: &'static str,
    choices: &[impl AsRef<str>],
    selected: Option<usize>,
    kit: &kit::Kit,
    on_pick: impl Fn(&mut AppState, usize, &mut Tx) + Clone + 'static,
) -> El {
    col().key(key).w_full().child(
        kit::SegmentedControl::new(choices, selected)
            .label(label)
            .width(None)
            .on_pick(on_pick)
            .build(kit),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a stepper is its key, value, palette, and two handlers"
)]
fn stepper(
    key: &str,
    value: String,
    style: Style,
    minus: impl Fn(&mut AppState) + Clone + 'static,
    plus: impl Fn(&mut AppState) + Clone + 'static,
) -> El {
    let colors = style.colors;
    let shades =
        components::tone_shades(components::ButtonTone::Neutral, style);
    row()
        .key(key)
        .w_fit()
        .items_center()
        .justify_end()
        .gap(SPACE_INLINE)
        .child(step_button(
            format!("{key}-minus"),
            &icons::MINUS,
            shades,
            colors,
            minus,
            "Decrease value",
        ))
        .child(
            row().w(40.0).h(44.0).items_center().justify_center().child(
                text(value)
                    .font(TextStyle::new(14.0, 600.0))
                    .color(colors.text),
            ),
        )
        .child(step_button(
            format!("{key}-plus"),
            &icons::PLUS,
            shades,
            colors,
            plus,
            "Increase value",
        ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a stepper button is its key, glyph, shades, ink, and handler"
)]
fn step_button(
    key: String,
    glyph: &'static rune::Icon,
    shades: components::Shades,
    colors: Palette,
    action: impl Fn(&mut AppState) + Clone + 'static,
    tip: &'static str,
) -> El {
    components::interaction(
        shades,
        el().key(key)
            .w(44.0)
            .h(44.0)
            .items_center()
            .justify_center()
            .radius(12.0)
            .fill(shades.fill)
            .cursor(rune::Cursor::Pointer)
            .help(tip)
            .child(components::icon(glyph, 16.0, colors.text)),
    )
    .on_press(action)
}

fn section_title(label: &'static str, colors: Palette) -> El {
    text(label)
        .font(TextStyle::new(13.0, 600.0))
        .color(colors.text)
}

fn caption(label: &'static str, colors: Palette, mobile: bool) -> El {
    text(label)
        .font(TextStyle::new(12.0, 400.0))
        .color(colors.subtext)
        .pl(if mobile { 0.0 } else { SPACE_GROUP })
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is defined by its mobile flag, label, control, and palette"
)]
fn setting_row(
    mobile: bool,
    label: &'static str,
    control: El,
    colors: Palette,
) -> El {
    let name = text(label)
        .font(TextStyle::new(13.0, 600.0))
        .color(if mobile { colors.subtext } else { colors.text });
    if mobile {
        col().gap(SPACE_GROUP).child(name).child(control)
    } else {
        row()
            .items_center()
            .justify_between()
            .gap(SPACE_SECTION)
            .child(name)
            .child(control.w(280.0))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::{
        Options,
        app::{self, Launch, State, View},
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

        let rect = rt
            .elements()
            .into_iter()
            .find(|element| element.label.as_deref() == Some("Again"))
            .map(|element| element.rect)
            .ok_or("no Again answer field")?;
        let x = rect[0] + rect[2] * 0.5;
        let y = rect[1] + rect[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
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
}
