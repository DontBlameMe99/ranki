mod add_card;
mod app;
mod bench;
mod brand;
mod browse;
mod build_info;
mod card_view;
mod components;
mod deck_options;
mod decks;
mod exam;
mod filtered_deck;
mod menu;
mod nav;
mod note_types;
mod review;
mod save;
mod selection;
mod settings;
mod sound;
mod statistics;
mod study_ahead;
mod sync;
mod tags;
#[cfg(test)]
mod ui_tests;

pub(crate) use ranki_components::{icons, pointer, theme};

use ranki_model::{Settings, Store};
use ranki_sync::SyncOutcome;
use rune::{App, AppSpec};
use std::env;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use app::SchedulerUpdate;
pub use bench::{BenchApp, BenchKey};
pub use ranki_model::ThemeChoice;
pub use sync::foreground;

pub(crate) const WINDOW_SIZE: (f32, f32) = (1280.0, 800.0);

pub type SettingsSaver =
    Arc<dyn Fn(&Settings) -> Result<(), String> + Send + Sync>;

pub type Options = Settings;

static ICON: &[u8] = include_bytes!("../../../assets/icons/ranki.png");

static FONTS: &[&[u8]] = &[
    include_bytes!("../assets/Inter-Regular.ttf"),
    include_bytes!("../assets/Inter-Medium.ttf"),
    include_bytes!("../assets/Inter-SemiBold.ttf"),
    include_bytes!("../assets/Inter-Bold.ttf"),
    include_bytes!("../assets/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/JetBrainsMono-Medium.ttf"),
];
#[expect(
    clippy::too_many_arguments,
    reason = "the public entry point receives the binary's full window configuration"
)]
pub fn run(
    store: Box<dyn Store>,
    options: Options,
    save_settings: SettingsSaver,
    sync_at_startup: bool,
    startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    shared_update: Option<String>,
    scheduler_update: app::SchedulerUpdate,
) {
    rune::set_app_id("ranki");
    if let Err(error) = rune::set_app_icon(ICON) {
        eprintln!("ranki: cannot set the app icon: {error}");
    }
    let spec = AppSpec {
        title: "Ranki",
        size: WINDOW_SIZE,
        min_size: Some((320.0, 480.0)),
        init: app::State::init,
        view: app::view,
        scenes: app::SCENES,
        fonts: FONTS,
        families: (theme::FONT_FAMILY, theme::MONO_FAMILY),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
    };
    let scene_seeded = env::args().any(|argument| {
        argument == "--scene" || argument.starts_with("--scene=")
    });
    #[cfg(feature = "frame-hud")]
    let (app, run_hud) = app::hud::hooks(App::new(spec));
    #[cfg(not(feature = "frame-hud"))]
    let app = App::new(spec);
    app.init(move || {
        let launch = app::Launch {
            store,
            options,
            save_settings,
            sync_at_startup,
            startup_sync_result,
            shared_update,
        };
        let mut state = if scene_seeded {
            app::State::launch(launch)
        } else {
            app::State::launch_loading(launch)
        };
        state.scheduler_update = scheduler_update;
        #[cfg(feature = "frame-hud")]
        {
            state.hud = run_hud;
        }
        state
    })
    .settle_ready(Duration::from_secs(5), |state| {
        !state.startup_load.pending()
    })
    .on_quit(|state, _tx| {
        if let Err(error) = state.save_now() {
            eprintln!("ranki: cannot save settings on quit: {error}");
        }
    })
    .on_focus(sync::focus)
    .run();
}
