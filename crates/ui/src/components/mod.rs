//! Shared widgets: buttons, keycaps, panels, icons, and the kit theme.

mod action;
mod badge;
mod deck;
mod look;
mod segmented;
mod surface;
pub mod tags;

pub use action::{button, button_keycap, dialog_button};
pub use badge::{
    icon, icon_button, icon_tile, keycap, keycap_tinted, status_dot,
};
pub use deck::{label as deck_label, path as deck_path};
pub use look::{
    ButtonTone, Shades, interaction, kit, pressable, tone_shades, tooltip_look,
};
#[cfg(test)]
pub use look::{TOOLTIP_DELAY, TOOLTIP_SWITCH_DELAY};
pub use segmented::Segmented;
pub use surface::{
    card_header, divider, modal_layer, modal_scrim, page_title, popup,
    search_shell,
};
