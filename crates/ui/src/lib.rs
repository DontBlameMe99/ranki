#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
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
mod screen_awake;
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

use ranki_model::Settings;
use rune::{App, AppSpec};
use std::env;
use std::sync::Arc;
use std::time::Duration;

pub use app::{SchedulerUpdate, Startup};
pub use bench::{BenchApp, BenchKey};
pub use ranki_model::ThemeChoice;
pub use screen_awake::keep_screen_awake;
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

pub fn run(startup: Startup) {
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
        let state = if scene_seeded {
            app::State::launch(startup)
        } else {
            app::State::launch_loading(startup)
        };
        #[cfg(feature = "frame-hud")]
        let mut state = state;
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
