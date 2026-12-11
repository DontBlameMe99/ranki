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
pub mod field;
pub mod fold;
pub mod icons;
pub mod look;
pub mod pointer;
pub mod popup;
pub mod screen;
pub mod segmented;
pub mod spinner;
pub mod tags;
pub mod theme;
pub mod tip;
pub mod tone;

mod button;

pub use badge::{
    icon, icon_button, icon_button_sized, icon_tile, keycap, keycap_tinted,
    status_dot,
};
pub use button::{button, button_keycap, dialog_button, toolbar_button};
pub use deck::{label as deck_label, path as deck_path};
pub use field::{LabelledField, SEARCH_WIDTH, SearchBar, divider, line_input};
pub use look::{kit, tooltip_look};
pub use popup::{
    Modal, close_on_outside_press, escape_enter, modal_actions, modal_scrim,
    popup, popup_backdrop,
};
pub use screen::{
    Page, card_header, empty_state, page_header, page_title, panel_frame,
    scrolling_panel,
};
pub use segmented::Segmented;
pub use spinner::{spinner, spinning_spinner};
pub use tags::CHIP_H;
pub use tip::{Tip, tip_layer};
pub use tone::{Shades, Tone, interaction, pressable, shades};
