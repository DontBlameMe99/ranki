//! Ranki's shared component kit.
//!
//! Every screen draws its surfaces, controls, and text from here, so a button,
//! a search bar, a popup, and a page keep one shape as screens change. The kit
//! knows nothing about Ranki's state: a component that needs a handler takes the
//! state type as a parameter, and `ranki-ui` binds them to the app's own state.
//!
//! The modules hold the theme tokens ([`theme`]), the icon set ([`icons`]), and
//! one module per component family.

pub mod badge;
pub mod deck;
pub mod fold;
pub mod icons;
pub mod look;
pub mod pointer;
pub mod segmented;
pub mod surface;
pub mod tags;
pub mod theme;

mod action;

pub use action::{
    button, button_icon, button_keycap, dialog_button, toolbar_button,
};
pub use badge::{
    icon, icon_button, icon_tile, keycap, keycap_tinted, status_dot,
};
pub use deck::{label as deck_label, path as deck_path};
pub use look::{
    ButtonTone, SCROLL_BAR_GAP, Shades, TOOLTIP_DELAY, TOOLTIP_SWITCH_DELAY,
    interaction, kit, page_scroll_bar, pressable, tone_shades, tooltip_look,
};
pub use segmented::Segmented;
pub use surface::{
    SelectionAction, card_header, close_on_outside_press, divider,
    modal_header, modal_layer, modal_scrim, page_title, popup, popup_backdrop,
    search_shell, selection_bar,
};
