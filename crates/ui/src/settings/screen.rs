//! Settings page: the scroll column that stacks every settings card.

use rune::{Cx, El, col};
use rune_kit as kit;

use crate::{app::State as AppState, components, sync, theme::page_padding};

use super::State;
use super::about::about_card;
use super::backup::backup_card;
use super::sections::{appearance_card, easy_days_card, study_card};
use crate::theme::Pad;
use crate::theme::Space;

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
                        .pad_x(page_x)
                        .pad_t(page_top)
                        .pad_b(page_bottom)
                        .gap_by(Space::SECTION)
                        .child(
                            components::page_title("Settings", colors.text)
                                .role("heading")
                                .level(1)
                                .margin_b(Space::INLINE),
                        )
                        .child(appearance)
                        .child(study)
                        .child(easy_days)
                        .child(backup)
                        .child(sync::view(state, cx))
                        .child(about_card(colors, compact)),
                ),
            kit::ScrollBarStyle::from_kit(&kit),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::iter;
    use std::ops::RangeInclusive;
    use std::sync::{Arc, Mutex};

    use ranki_format::backup::{LATEST_BACKUP, data_dir};
    use rune::{Env, Runtime};

    use crate::{
        Options,
        app::{self, Launch, State, View},
        build_info,
        settings::about::address,
        settings::study::set_leech_enabled,
        sync::{self, SyncActivity},
        theme,
    };

    fn settings_runtime(
        size: (f32, f32),
        dark: bool,
    ) -> Result<Runtime<State>, String> {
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
            shared_update: None,
        });
        let _ = state.store.set_rollover(0);
        state.settings.rollover = 0;
        let mut rt = Runtime::new(state, app::view, size, Env::new(dark, 1.0));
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
        let rt = settings_runtime((1280.0, 800.0), true)?;
        let scroll = by_key(&rt, "settings-scroll");
        assert_eq!(scroll.fill.hex(), "#181825ff");
        near(
            scroll.rect[2],
            1280.0 - theme::NAV_WIDTH,
            "desktop scroll width",
        );

        let cards = [
            ("settings-appearance", 102.0, 407.0),
            ("settings-study", 533.0, 495.0),
            ("settings-easy-days", 1052.0, 255.0),
            ("settings-backup", 1331.0, 389.0),
            ("settings-sync", 1744.0, 235.0),
            ("settings-about", 2003.0, 386.0),
        ];
        let mut previous_bottom = None;
        for (key, y, height) in cards {
            let card = by_key(&rt, key);
            near(
                card.rect[0],
                theme::NAV_WIDTH + theme::page_padding(false).0.px(),
                key,
            );
            near(card.rect[1], y, key);
            near(
                card.rect[2],
                theme::page_width(1280.0, theme::NAV_WIDTH),
                key,
            );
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
        for url in [build_info::ISSUES, build_info::SOURCE] {
            let shown = address(url);
            assert!(
                rt.elements().iter().any(|element| {
                    element.path.starts_with(&prefix)
                        && element.role == "link"
                        && element.key.as_deref() == Some(url)
                        && element.text.as_deref() == Some(shown.as_str())
                }),
                "missing a link to {url} shown as {shown} in the About card"
            );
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
            near(field.radius, 12.0, key);
            assert_eq!(field.fill.hex(), "#1e1e2eff", "{key} fill");
        }

        for key in ["study-leech", "backup-enabled", "sync-auto"] {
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

        let sign_out = by_key(&rt, "sync-sign-out");
        assert_eq!(sign_out.fill.hex(), "#00000000");
        assert_eq!(
            sign_out.border_color.map_or(0.0, |edge| edge.a),
            0.0,
            "a ghost action paints no rim"
        );

        let wide = settings_runtime((1920.0, 1080.0), true)?;
        let wide_card = by_key(&wide, "settings-appearance");
        near(
            wide_card.rect[2],
            theme::page_width(1920.0, theme::NAV_WIDTH),
            "wide card width",
        );

        let rt = settings_runtime((390.0, 844.0), true)?;
        let appearance = by_key(&rt, "settings-appearance");
        near(appearance.rect[0], 24.0, "phone card x");
        near(appearance.rect[2], 342.0, "phone card width");
        near(appearance.rect[3], 664.0, "phone appearance height");

        let theme = by_key(&rt, "appearance-theme");
        near(theme.rect[0], 53.0, "phone theme x");
        near(theme.rect[3], 50.0, "phone theme height");
        let sunday = by_key(&rt, "study-easy-6");
        assert!(
            sunday.rect[0] + sunday.rect[2] <= 390.0,
            "all seven easy-day columns must fit on phone"
        );

        let about = by_key(&rt, "settings-about");
        near(about.rect[0], 24.0, "phone about x");
        near(about.rect[2], 342.0, "phone about width");
        let report = by_key(&rt, "about-report-issue");
        let source = by_key(&rt, "about-source");
        for value in [report, source] {
            assert!(
                value.rect[0] >= about.rect[0]
                    && value.rect[0] + value.rect[2]
                        <= about.rect[0] + about.rect[2],
                "an About link must fit inside the card on phone"
            );
        }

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
        let mut rt = settings_runtime((1280.0, 800.0), true)?;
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
    fn the_about_version_and_commit_open_their_pages() -> Result<(), String> {
        let mut rt = settings_runtime((1280.0, 800.0), true)?;
        scrolled(&mut rt, "settings-about");
        let mut cases = vec![build_info::release()];
        cases.extend(build_info::commit());
        for expected in cases {
            let point = rt
                .find(&expected)
                .ok_or_else(|| format!("no link to {expected}"))?;
            rt.pointer_move(point.0, point.1);
            rt.frame(0.05);
            assert_eq!(rt.cursor(), rune::Cursor::Pointer, "{expected}");
            rt.pointer_down(point.0, point.1);
            rt.pointer_up(point.0, point.1);
            rt.frame(0.05);
            assert_eq!(rt.take_url_requests(), vec![expected.clone()]);
        }
        Ok(())
    }

    #[test]
    fn the_export_data_rows_say_where_the_copies_land() -> Result<(), String> {
        let rt = settings_runtime((1280.0, 800.0), true)?;
        let directory = data_dir(&rt.state.options.paths.collection)
            .display()
            .to_string();
        let newest = format!("Newest copy at {LATEST_BACKUP}\n{directory}");
        let export =
            format!("Saves to the file you choose\nStarting in {directory}");

        let helps: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.help)
            .collect();
        assert_eq!(
            helps.iter().filter(|help| **help == newest).count(),
            2,
            "the launch copy and Back up now name the newest file"
        );
        assert!(
            helps.contains(&export),
            "the export row names where its dialog starts: {helps:?}"
        );
        Ok(())
    }

    /// WCAG AA: 4.5:1 for body text, 3:1 for large text and control edges.
    #[test]
    fn settings_text_and_edges_clear_wcag_aa() -> Result<(), String> {
        let cases = [
            (true, (1280.0, 800.0)),
            (true, (390.0, 844.0)),
            (false, (1280.0, 800.0)),
            (false, (390.0, 844.0)),
        ];
        for (dark, size) in cases {
            let mut rt = settings_runtime(size, dark)?;
            // The cards' switches start on; measure the off track as well.
            rt.update(|state, _tx| set_leech_enabled(state, false));
            rt.frame(0.2);
            assert_cards(&rt, (dark, size));
        }
        Ok(())
    }

    fn assert_cards(rt: &Runtime<State>, context: (bool, (f32, f32))) {
        const CARDS: [&str; 6] = [
            "settings-appearance",
            "settings-study",
            "settings-easy-days",
            "settings-backup",
            "settings-sync",
            "settings-about",
        ];
        let cards = Cards::new(rt, context);
        let backdrop = cards.element("settings-scroll");
        assert_eq!(backdrop.fill.hex(), flavor_fill(context.0), "flavor");
        for card in CARDS {
            assert!(
                cards
                    .elements
                    .iter()
                    .any(|element| element.path.contains(card)),
                "no elements render under {card}"
            );
        }
        for element in cards.elements.iter().filter(|element| {
            element.opacity > 0.9
                && CARDS.iter().any(|card| element.path.contains(card))
        }) {
            cards.assert_text(element);
            cards.assert_edge(element);
        }
        for key in ["study-threshold", "study-rollover", "backup-keep"] {
            cards.assert_ring(key);
        }
        for key in [
            "appearance-theme",
            "appearance-motion",
            "appearance-math-syntax",
            "study-action",
        ] {
            cards.assert_rim_at(key, "segmented track");
            cards.assert_pill(key);
        }
        // One builder draws every track's pill, so a rim on the first one is
        // a rim on all of them. It is the one rim the track already paints.
        let pill = rt
            .presented_pose("indicator")
            .expect("the picked segment draws a pill");
        assert!(pill.shadows().is_empty(), "the pill paints no shadow rim");
        for key in ["study-leech", "backup-enabled"] {
            cards.assert_switch(key);
        }
    }

    /// One render's elements, the ring each keyed element paints, and the
    /// appearance being measured.
    struct Cards {
        elements: Vec<rune::ElementInfo>,
        rings: Vec<(String, rune::Color)>,
        context: (bool, (f32, f32)),
    }

    impl Cards {
        #[expect(
            clippy::excessive_nesting,
            reason = "one render of elements and poses is one sequence"
        )]
        fn new(rt: &Runtime<State>, context: (bool, (f32, f32))) -> Self {
            let elements = rt.elements();
            let rings = elements
                .iter()
                .filter_map(|element| {
                    let key = element.key.clone()?;
                    Some((key.clone(), Self::ring(rt, &key)?))
                })
                .collect();
            Self {
                elements,
                rings,
                context,
            }
        }

        /// A zero blur shadow on the element itself: how the kit draws a
        /// field's or a segmented track's rim.
        fn ring(rt: &Runtime<State>, key: &str) -> Option<rune::Color> {
            let pose = rt.presented_pose(key)?;
            let shadow = pose
                .shadows()
                .iter()
                .find(|shadow| shadow.blur == 0.0 && !shadow.inset)?;
            Some(shadow.color)
        }

        fn element(&self, key: &str) -> &rune::ElementInfo {
            self.elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing element {key}"))
        }

        /// The nearest ancestor's opaque fill: what a control or its ink sits on.
        #[expect(
            clippy::excessive_nesting,
            reason = "walking up a path reads as one chain"
        )]
        fn backdrop(&self, element: &rune::ElementInfo) -> rune::Color {
            let parents =
                iter::successors(Some(element.path.clone()), |path| {
                    path.rfind('/').map(|index| path[..index].to_owned())
                })
                .skip(1);
            parents
                .filter_map(|path| {
                    self.elements
                        .iter()
                        .find(|other| other.path == path && other.fill.a > 0.5)
                })
                .map(|other| other.fill)
                .next()
                .unwrap_or_else(|| {
                    panic!("no painted backdrop for {}", element.path)
                })
        }

        #[expect(
            clippy::excessive_nesting,
            reason = "one element's ink, size, and ratio read as one block"
        )]
        fn assert_text(&self, element: &rune::ElementInfo) {
            let Some(ink) =
                element.text_color.filter(|_| element.text.is_some())
            else {
                return;
            };
            let large = element.text_style.as_ref().is_some_and(|style| {
                style.size >= 24.0
                    || (style.size >= 18.5 && style.weight >= 700.0)
            });
            let floor = if large { 3.0 } else { 4.5 };
            let ratio = theme::contrast(ink, self.backdrop(element));
            assert!(
                ratio >= floor,
                "{:?} text is {ratio:.2}:1, under {floor}:1 {:?}",
                element.text,
                self.context
            );
        }

        #[expect(
            clippy::excessive_nesting,
            reason = "a control's border, its ring, and a field's wrapper are one either-or"
        )]
        fn assert_edge(&self, element: &rune::ElementInfo) {
            let controls =
                ["textbox", "spinbutton", "button", "radio", "radiogroup"];
            let ring = self.ring_of(element);
            let edge =
                element.border_color.filter(|edge| edge.a > 0.0).or(ring);
            if !controls.contains(&element.role) || edge.is_none() {
                return;
            }
            // A textbox over another textbox is a whole field or a settings row, label
            // included: it only routes a tap inward, so the box inside paints the rim the
            // reader sees.
            if element.role == "textbox" && self.wraps_textbox(element) {
                return;
            }
            let label = format!("{:?} {}", element.key, element.role);
            rim_ratio(edge, self.backdrop(element), &label);
        }

        /// Whether a textbox draws inside the element under test.
        #[expect(
            clippy::excessive_nesting,
            reason = "the wrapper is found by one chain over the rendered elements"
        )]
        fn wraps_textbox(&self, element: &rune::ElementInfo) -> bool {
            let prefix = format!("{}/", element.path);
            self.elements.iter().any(|other| {
                other.role == "textbox" && other.path.starts_with(&prefix)
            })
        }

        /// A field or segmented track must paint its rim, not just clear it.
        fn assert_ring(&self, key: &str) {
            let element = self.element(key);
            let ring = self
                .ring_of(element)
                .unwrap_or_else(|| panic!("{key} has no ring"));
            rim_ratio(Some(ring), self.backdrop(element), key);
        }

        fn ring_of(&self, element: &rune::ElementInfo) -> Option<rune::Color> {
            let key = element.key.as_ref()?;
            self.rings
                .iter()
                .find(|(other, _)| other == key)
                .map(|(_, color)| *color)
        }

        fn assert_rim_at(&self, key: &str, kind: &str) {
            let element = self.element(key);
            let label = format!("{key} {kind}");
            rim_ratio(element.border_color, self.backdrop(element), &label);
        }

        /// The picked segment's pill must fill that segment's slot and paint
        /// no rim of its own, so the track's one rim is the only border.
        #[expect(
            clippy::excessive_nesting,
            reason = "finding the pill and the slot it fills reads as one chain"
        )]
        #[expect(
            clippy::float_cmp,
            reason = "a pill inside its slot shares the slot's laid-out rect exactly"
        )]
        fn assert_pill(&self, key: &str) {
            let track = self.element(key);
            let prefix = format!("{}/", track.path);
            let pill = self
                .elements
                .iter()
                .find(|element| element.path == format!("{prefix}indicator"))
                .unwrap_or_else(|| panic!("{key} has no pill"));
            assert_eq!(pill.border_color, None, "{key} pill paints no rim");
            let filled = self.elements.iter().any(|element| {
                element.path.starts_with(&prefix)
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|other| other.starts_with("segment"))
                    && element.rect == pill.rect
            });
            assert!(filled, "{key} pill fills its picked segment");
        }

        /// The off switch keeps its `surface1` fill, so a one point transition
        /// under the keyed root carries its boundary.
        #[expect(
            clippy::excessive_nesting,
            reason = "finding the track under the keyed root reads as one chain"
        )]
        fn assert_switch(&self, key: &str) {
            let root = self.element(key);
            let prefix = format!("{}/", root.path);
            let track = self.elements.iter().find(|element| {
                element.path.starts_with(&prefix)
                    && element.key.as_deref() == Some("control")
            });
            let edge = track.and_then(|found| found.border_color);
            let label = format!("{key} switch");
            rim_ratio(edge, self.backdrop(root), &label);
        }
    }

    /// The page behind the cards, per appearance: the flavor under test.
    fn flavor_fill(dark: bool) -> &'static str {
        if dark { "#181825ff" } else { "#e6e9efff" }
    }

    /// Panics unless an edge clears the 3:1 WCAG asks of a control boundary.
    fn rim_ratio(edge: Option<rune::Color>, painted: rune::Color, label: &str) {
        let rim = edge.unwrap_or_else(|| panic!("{label} has no rim"));
        let ratio = theme::contrast(rim, painted);
        assert!(ratio >= 3.0, "{label} rim is {ratio:.2}:1, under 3:1");
    }

    #[test]
    fn easy_days_fits_without_a_scroll_bar() -> Result<(), String> {
        for width in [320.0, 390.0, 700.0, 794.0, 860.0, 861.0, 1280.0] {
            assert_easy_days_fit(width)?;
        }
        Ok(())
    }

    fn assert_easy_days_fit(width: f32) -> Result<(), String> {
        let rt = settings_runtime((width, 844.0), true)?;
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

    /// Every sync card state ends like a settings row: its last control keeps
    /// the row's 14 point padding above the card's 9 point floor. A body that
    /// ends in a bare control used to sit 9 points from the edge.
    #[test]
    fn every_sync_card_state_keeps_its_bottom_room() -> Result<(), String> {
        for size in [(1280.0, 800.0), (390.0, 844.0)] {
            let mut rt = settings_runtime(size, true)?;
            bottom_room(&rt, "sync-auto", size);

            rt.update(|state, _tx| state.sync.signed_in = false);
            rt.frame(0.2);
            bottom_room(&rt, "sync-sign-in", size);

            rt.update(|state, _tx| state.sync.signed_in = true);
            rt.state.sync.conflict =
                Some(String::from("the collections differ"));
            rt.frame(0.2);
            bottom_room(&rt, "sync-keep-local", size);

            // Polling clears a running step it did not start, so the rows
            // render from the state alone.
            rt.poll = None;
            rt.update(|state, _tx| state.sync.conflict = None);
            rt.state.sync.running = Some(SyncActivity::Syncing);
            rt.frame(0.2);
            assert!(
                rt.elements().iter().any(
                    |element| element.text.as_deref() == Some("Syncing...")
                ),
                "a running sync says so in the status row at {size:?}"
            );
            bottom_room(&rt, "sync-auto", size);

            // A sign-in keeps its own step on screen instead of the rows.
            rt.update(|state, _tx| state.sync.signed_in = false);
            rt.frame(0.2);
            bottom_room(&rt, "sync-panel-activity", size);
        }
        Ok(())
    }

    /// Room between a sync card control and the card's bottom edge.
    fn bottom_room(rt: &Runtime<State>, key: &str, size: (f32, f32)) {
        // The idle row centers its switch in a 76pt row, so it lands at 31.
        const ROOM: RangeInclusive<f32> = 23.0..=31.0;
        let card = by_key(rt, "settings-sync");
        let control = by_key(rt, key);
        let room =
            card.rect[1] + card.rect[3] - (control.rect[1] + control.rect[3]);
        assert!(
            ROOM.contains(&room),
            "{key} sits {room} from the card at {size:?}"
        );
    }

    /// A sync that lands while the settings page is open must put its stamp on
    /// screen and keep the page waking until the job does. The media refresh it
    /// starts leaves the stamp in place: the collection is already in step.
    #[test]
    #[expect(
        clippy::excessive_nesting,
        reason = "the test wires two background runners and the page it draws"
    )]
    fn a_sync_that_lands_on_the_page_shows_its_stamp() -> Result<(), String> {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::thread;
        use std::time::Duration;

        let refreshing = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let mut rt = settings_runtime((1280.0, 800.0), true)?;
        let media_running = Arc::clone(&refreshing);
        let media_release = Arc::clone(&release);
        rt.update(|state, tx| {
            state.sync.sync_run = Arc::new(|_, _, _, _, _| {
                thread::sleep(Duration::from_millis(150));
                Ok(ranki_sync::SyncedCollection {
                    outcome: ranki_sync::SyncOutcome::NoChanges,
                    media_usn: 0,
                    staged: None,
                })
            });
            state.sync.media_run = Arc::new(move |_, _, _, _, _, _, _| {
                media_running.store(true, Ordering::SeqCst);
                while !media_release.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            });
            app::dispatch(state, app::UiAction::SyncNow, tx);
        });
        let mut now = 0.2;
        let mut step = |rt: &mut Runtime<State>| {
            now += 1.0 / 60.0;
            rt.frame(now);
            thread::sleep(Duration::from_millis(5));
        };
        let mut frames = 0;
        while !refreshing.load(Ordering::SeqCst) {
            step(&mut rt);
            assert!(
                rt.wake_deadline().is_some(),
                "nothing wakes the page while a sync runs"
            );
            frames += 1;
            assert!(frames < 500, "the sync never reached the media refresh");
        }
        assert!(
            matches!(
                rt.state.sync.running,
                Some(SyncActivity::DownloadingMedia)
            ),
            "the media refresh never started"
        );
        let status = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .find(|text| {
                text.starts_with("Last synced") || text == "Syncing..."
            })
            .ok_or("the sync card dropped its status row")?;
        assert!(
            status.starts_with("Last synced"),
            "a finished sync still reads {status:?} while media refreshes"
        );

        release.store(true, Ordering::SeqCst);
        let mut frames = 0;
        while rt.state.sync.running.is_some() {
            step(&mut rt);
            frames += 1;
            assert!(frames < 500, "the page stayed in the running state");
        }
        Ok(())
    }
}
