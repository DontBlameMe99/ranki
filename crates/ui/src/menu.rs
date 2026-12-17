use rune::{Icon, Tx};
use rune_kit as kit;

use crate::app::State as AppState;

pub fn item(label: impl Into<String>, icon: &'static Icon) -> kit::MenuItem {
    kit::MenuItem::new(label).icon(icon)
}

pub type MenuHandler = Box<dyn Fn(&mut AppState, &mut Tx)>;

pub struct ToggleItem {
    pub label: String,
    pub key: &'static str,
    pub icon: &'static Icon,
    pub handler: MenuHandler,
}

#[must_use]
pub fn toggle_item(spec: ToggleItem) -> kit::MenuItem {
    let label = spec.label;
    let key = spec.key;
    let icon = spec.icon;
    let handler = spec.handler;
    item(label, icon).key(key).on_select_tx(
        move |state: &mut AppState, tx: &mut Tx| {
            state.browse.close_menu();
            handler(state, tx);
        },
    )
}
