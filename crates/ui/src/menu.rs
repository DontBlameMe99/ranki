//! Right-click menu rows.

use rune::Icon;
use rune_kit as kit;

/// A menu row with the icon that sits before its label.
///
/// Every row in this crate is built here, so each one gets an icon and shares
/// the same left edge.
pub fn item(label: impl Into<String>, icon: &'static Icon) -> kit::MenuItem {
    kit::MenuItem::new(label).icon(icon)
}
