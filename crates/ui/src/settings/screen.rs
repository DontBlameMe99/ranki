//! Settings page: the scroll column that stacks every settings card.

use rune::{Cx, El, col};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, sync,
    theme::{SPACE_SECTION, page_padding},
};

use super::State;
use super::about::about_card;
use super::backup::backup_card;
use super::sections::{
    answer_keys_card, appearance_card, easy_days_card, study_card,
};

impl State {
    #[expect(
        clippy::unused_self,
        reason = "the screen contract keeps view on State and reads only state"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let kit = state.kit();
        let compact = state.width <= 860.0;
        let (page_x, page_top, page_bottom) = page_padding(compact);

        let appearance = appearance_card(state, colors, compact);

        let study = study_card(state, colors, compact);
        let answer_keys = answer_keys_card(state, colors, compact);
        let easy_days = easy_days_card(state, colors, compact);
        let backup = backup_card(state, colors, compact);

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
                        .child(backup)
                        .child(sync::view(state, cx))
                        .child(about_card(state, colors, compact)),
                ),
            kit::ScrollBarStyle::from_kit(&kit),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::{
        Options,
        app::{self, Launch, State, View},
        build_info, sync, theme,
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
        assert_eq!(rt.state.settings.key_fields[0].text, "q");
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
        assert_eq!(rt.state.settings.key_fields[0].text, "ctrl+shift+a");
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
            ("settings-appearance", 102.0, 317.0),
            ("settings-study", 443.0, 479.0),
            ("settings-answer-keys", 946.0, 298.0),
            ("settings-easy-days", 1268.0, 373.0),
            ("settings-backup", 1665.0, 384.0),
            ("settings-sync", 2073.0, 232.0),
            ("settings-about", 2329.0, 305.0),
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

        let about = by_key(&rt, "settings-about");
        let prefix = format!("{}/", about.path);
        let version = format!("v{}", build_info::VERSION);
        for copy in [version.as_str(), build_info::COMMIT] {
            assert!(
                rt.elements().iter().any(|element| {
                    element.path.starts_with(&prefix)
                        && element.text.as_deref() == Some(copy)
                }),
                "missing {copy} in the About card"
            );
        }
        for key in ["about-report-issue", "about-source"] {
            let button = by_key(&rt, key);
            assert_eq!(button.role, "button", "{key} role");
            near(button.rect[3], 44.0, key);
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
        ] {
            let control = by_key(&rt, key);
            near(control.rect[3], 50.0, key);
            near(control.radius, 12.0, key);
            assert_eq!(control.fill.hex(), "#181825ff", "{key} fill");
        }

        for key in ["study-threshold", "study-rollover", "backup-keep"] {
            let field = by_key(&rt, key);
            near(field.rect[2], 170.0, key);
            near(field.rect[3], 44.0, key);
            near(field.radius, 6.0, key);
            assert_eq!(field.fill.hex(), "#1e1e2eff", "{key} fill");
        }

        for key in [
            "study-leech",
            "study-load-balancing",
            "backup-enabled",
            "sync-auto",
        ] {
            let toggle = by_key(&rt, key);
            near(toggle.rect[2], 52.0, key);
            near(toggle.rect[3], 32.0, key);
            let prefix = format!("{}/", toggle.path);
            assert!(
                rt.elements().into_iter().any(|element| {
                    element.path.starts_with(&prefix)
                        && (element.radius - 16.0).abs() <= 0.1
                }),
                "missing track for {key}"
            );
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
        near(appearance.rect[3], 484.0, "phone appearance height");

        let first = by_key(&rt, "study-answer-0");
        let second = by_key(&rt, "study-answer-1");
        near(first.rect[0], 45.0, "phone answer column 1");
        near(second.rect[0], 201.0, "phone answer column 2");
        near(first.rect[2], 144.0, "phone answer width");
        near(first.rect[3], 56.0, "phone answer height");

        let theme = by_key(&rt, "appearance-theme");
        near(theme.rect[0], 45.0, "phone theme x");
        near(theme.rect[3], 50.0, "phone theme height");
        let sunday = by_key(&rt, "study-easy-6");
        assert!(
            sunday.rect[0] + sunday.rect[2] <= 390.0,
            "all seven easy-day columns must fit on phone"
        );

        let about = by_key(&rt, "settings-about");
        near(about.rect[0], 16.0, "phone about x");
        near(about.rect[2], 358.0, "phone about width");
        let report = by_key(&rt, "about-report-issue");
        let source = by_key(&rt, "about-source");
        assert!(
            source.rect[0] + source.rect[2] <= about.rect[0] + about.rect[2],
            "both About links must fit on phone"
        );
        assert!(report.rect[0] >= about.rect[0], "report link starts inside");

        Ok(())
    }

    /// Scrolls the page until `key` sits in the window, then its rect.
    fn scrolled(rt: &mut Runtime<State>, key: &str) -> [f32; 4] {
        let mut rect = by_key(rt, key).rect;
        let mut steps: usize = 0;
        while (rect[1] < 120.0 || rect[1] + rect[3] > 700.0) && steps < 20 {
            rt.wheel(640.0, 400.0, -120.0);
            rt.frame(0.05);
            rect = by_key(rt, key).rect;
            steps = steps.saturating_add(1);
        }
        rect
    }

    #[test]
    fn the_about_links_open_the_repository() -> Result<(), String> {
        let mut rt = settings_runtime((1280.0, 800.0))?;
        for (key, expected) in [
            ("about-report-issue", build_info::ISSUES),
            ("about-source", build_info::SOURCE),
        ] {
            let rect = scrolled(&mut rt, key);
            let point = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
            rt.pointer_down(point.0, point.1);
            rt.pointer_up(point.0, point.1);
            rt.frame(0.05);
            assert_eq!(
                rt.take_url_requests(),
                vec![expected.to_owned()],
                "{key}"
            );
        }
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
        for day in 0..super::super::study::DAYS.len() {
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
