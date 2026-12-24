mod actions;
mod screen;
mod state;
mod transfer;
mod tree;
mod view;

pub use self::{
    actions::{handle, navigation_blocked, navigation_keys, remove_deck},
    screen::{dialogs_overlay, menu_overlay, view as render},
    state::{Counts, MenuState, State, apply, needs_refresh, poll, refresh},
    transfer::{
        seed_csv_scene as seed_csv_import, seed_import,
        seed_scene as seed_export,
    },
};
use crate::app::State as AppState;
use crate::theme::Style;

fn state_colors(state: &AppState) -> Style {
    Style::new(state.colors(), state.theme())
}
