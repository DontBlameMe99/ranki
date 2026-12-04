//! Shared widgets: buttons, keycaps, panels, icons, and the kit theme.

mod action;
mod badge;
mod deck;
pub mod fold;
mod look;
mod segmented;
mod surface;
pub mod tags;

pub use action::{
    button, button_icon, button_keycap, dialog_button, toolbar_button,
};
pub use badge::{
    icon, icon_button, icon_tile, keycap, keycap_tinted, status_dot,
};
pub use deck::{label as deck_label, path as deck_path};
pub use look::{
    ButtonTone, Shades, interaction, kit, page_scroll_bar, pressable,
    tone_shades, tooltip_look,
};
#[cfg(test)]
pub use look::{SCROLL_BAR_GAP, TOOLTIP_DELAY, TOOLTIP_SWITCH_DELAY};
pub use segmented::Segmented;
pub use surface::{
    SelectionAction, card_header, close_on_outside_press, divider,
    modal_header, modal_layer, modal_scrim, page_title, popup, popup_backdrop,
    search_shell, selection_bar,
};
