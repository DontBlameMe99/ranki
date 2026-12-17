mod actions;
mod archive;
mod csv_import;
mod screen;
mod state;
mod tree;
mod view;

pub use self::{
    actions::{handle, navigation_blocked, navigation_keys, remove_deck},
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
