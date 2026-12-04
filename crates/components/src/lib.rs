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
pub mod tags;
pub mod theme;
pub mod tone;

mod button;

pub use badge::{
    ICON_BUTTON_GLYPH, ICON_BUTTON_TARGET, icon, icon_button, icon_tile,
    keycap, keycap_tinted, status_dot,
};
pub use button::{button, button_keycap, dialog_button, toolbar_button};
pub use deck::{label as deck_label, path as deck_path};
pub use field::{SearchBar, divider, search_shell, text_field};
pub use look::{
    SCROLL_BAR_GAP, TOOLTIP_DELAY, TOOLTIP_SWITCH_DELAY, kit, page_scroll_bar,
    tooltip_look,
};
pub use popup::{
    KeyPreview, Modal, action as dialog_action, close_on_outside_press,
    dialog_body, modal_actions, modal_header, modal_layer, modal_scrim, popup,
    popup_backdrop, section_label,
};
pub use screen::{
    Page, SelectionAction, card_header, empty_state, page_header,
    page_is_compact, page_title, panel, selection_bar,
};
pub use segmented::Segmented;
pub use tags::{CHIP_H, MIN_H, PAD_X, PAD_Y};
pub use tone::{Shades, Tone, interaction, pressable, shades};
