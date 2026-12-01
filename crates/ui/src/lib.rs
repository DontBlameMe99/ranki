//! Ranki's window, view state, and card renderer, built with Rune.
//!
//! The binary supplies the shared settings and a store. This crate owns the
//! window, every screen, and the card renderer. The same view renders on
//! desktop and phone widths.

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
mod icons;
mod nav;
mod persist;
mod review;
mod settings;
mod sound;
mod statistics;
mod study_ahead;
mod sync;
mod theme;
#[cfg(test)]
mod ui_tests;

use ranki_model::{Settings, Store};
use ranki_sync::SyncOutcome;
use rune::{App, AppSpec};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use app::SchedulerUpdate;
pub use bench::{BenchApp, BenchKey};
pub use ranki_model::ThemeChoice;

/// Writes settings changed in the window back to the shared config file.
pub type SettingsSaver =
    Arc<dyn Fn(&Settings) -> Result<(), String> + Send + Sync>;

/// Settings for the window, shared with the command line.
pub type Options = Settings;

static FONTS: &[&[u8]] = &[
    include_bytes!("../assets/Inter-Regular.ttf"),
    include_bytes!("../assets/Inter-Medium.ttf"),
    include_bytes!("../assets/Inter-SemiBold.ttf"),
    include_bytes!("../assets/Inter-Bold.ttf"),
    include_bytes!("../assets/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/JetBrainsMono-Medium.ttf"),
];
/// Opens the native window and runs the Rune event loop.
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
    scheduler_update: app::SchedulerUpdate,
) {
    rune::set_app_id("ranki");
    let spec = AppSpec {
        title: "Ranki",
        size: (1280.0, 800.0),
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
    App::new(spec)
        .init(move || {
            let mut state = app::State::launch_loading(app::Launch {
                store,
                options,
                save_settings,
                sync_at_startup,
                startup_sync_result,
            });
            state.scheduler_update = scheduler_update;
            state
        })
        // A headless capture waits for the collection read, so a snapshot of
        // the real collection shows the decks instead of an empty table.
        .settle_ready(Duration::from_secs(5), |state| {
            !state.startup_load.pending()
        })
        .on_quit(|state, _tx| {
            if let Err(error) = state.save_now() {
                eprintln!("ranki: cannot save settings on quit: {error}");
            }
        })
        .run();
}
