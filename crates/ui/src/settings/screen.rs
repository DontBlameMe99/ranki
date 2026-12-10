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
    use std::sync::{Arc, Mutex};

    use ranki_format::backup::{LATEST_BACKUP, data_dir};
    use rune::{Env, Runtime};

    use crate::{
        Options,
        app::{self, Launch, State, View},
        build_info,
        sync::{self, SyncActivity},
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
