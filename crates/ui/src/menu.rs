//! Right-click menu rows.

use rune::{Icon, Tx};
use rune_kit as kit;

use crate::app::State as AppState;

/// A menu row with the icon that sits before its label.
///
/// Every row in this crate is built here, so each one gets an icon and shares
/// the same left edge.
pub fn item(label: impl Into<String>, icon: &'static Icon) -> kit::MenuItem {
    kit::MenuItem::new(label).icon(icon)
}

/// A menu row that closes the Browse card menu, then runs `handler`.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a menu row is its label, key, icon, and handler"
)]
pub fn toggle_item(
    label: impl Into<String>,
    key: &'static str,
    icon: &'static Icon,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> kit::MenuItem {
    item(label, icon).key(key).on_select_tx(
        move |state: &mut AppState, tx: &mut Tx| {
            state.browse.close_menu();
            handler(state, tx);
        },
    )
}

/// A menu row that closes the Browse card menu, then opens `handler`'s prompt.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a menu row is its label, key, icon, and handler"
)]
pub fn prompt_item(
    label: impl Into<String>,
    key: &'static str,
    icon: &'static Icon,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> kit::MenuItem {
    toggle_item(label, key, icon, handler)
}
