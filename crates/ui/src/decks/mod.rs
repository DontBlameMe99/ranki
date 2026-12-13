//! Decks screen: due summary, forecast, and the deck table.
#![expect(
    clippy::absolute_paths,
    clippy::excessive_nesting,
    clippy::map_unwrap_or,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_value,
    clippy::option_if_let_else,
    clippy::or_fun_call,
    clippy::redundant_clone,
    clippy::semicolon_if_nothing_returned,
    clippy::shadow_reuse,
    clippy::struct_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "the deck screen renders one tree of builders and routes one shared action enum"
)]

mod actions;
mod archive;
mod csv_import;
mod screen;
mod state;
mod tree;
mod view;

pub use self::{
    actions::{
        handle, navigation_blocked, navigation_keys, open_menu, remove_deck,
    },
    archive::{seed_import, seed_scene as seed_export},
    csv_import::seed_scene as seed_csv_import,
    screen::{dialogs_overlay, menu_overlay},
    state::{Counts, MenuState, State, apply, needs_refresh, poll, refresh},
};
use crate::app::State as AppState;
use crate::theme::Style;

fn state_colors(state: &AppState) -> Style {
    Style::new(state.colors(), state.theme())
}
