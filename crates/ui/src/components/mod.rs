//! The shared kit bound to Ranki's state.
//!
//! Every component comes from [`ranki_components`]. A control that records a
//! press or runs a handler needs the app's state type, which this module fixes
//! to [`AppState`], so screens name one path and no type argument.

use crate::app::State as AppState;
use ranki_components::theme::Style;
use rune::{El, Icon, Tx};

pub use ranki_components::*;

use ranki_components::surface::SelectionAction as SharedSelectionAction;

/// A filled action button `label` wide. Attach its handler with `.on_press`.
#[must_use]
pub fn button(style: Style, tone: ButtonTone, label: impl Into<String>) -> El {
    ranki_components::button::<AppState>(style, tone, label)
}

/// A filled action button with a leading icon, `label` wide.
#[must_use]
pub fn button_icon(
    style: Style,
    tone: ButtonTone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    ranki_components::button_icon::<AppState>(style, tone, glyph, label)
}

/// The neutral action in a screen's header: an icon, `label`, and key `key`.
#[must_use]
pub fn toolbar_button(
    style: Style,
    glyph: &'static Icon,
    label: &'static str,
    key: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    ranki_components::toolbar_button::<AppState>(
        style, glyph, label, key, handler,
    )
}

/// A dialog action with its key and optional trailing keycap.
#[must_use]
pub fn dialog_button(
    style: Style,
    tone: ButtonTone,
    key: impl Into<String>,
    label: impl Into<String>,
    keycap: Option<&'static str>,
) -> El {
    ranki_components::dialog_button::<AppState>(
        style, tone, key, label, keycap,
    )
}

/// Applies one interaction's rest, hover, pressed, and focus visuals.
#[must_use]
pub fn interaction(shades: Shades, element: El) -> El {
    ranki_components::interaction::<AppState>(shades, element)
}

/// [`interaction`] plus the pointer cursor that pressable controls show.
#[must_use]
pub fn pressable(shades: Shades, element: El) -> El {
    ranki_components::pressable::<AppState>(shades, element)
}

/// The label and handler of a selection bar's action.
pub type SelectionAction<S> = SharedSelectionAction<S>;

/// A bar above a list: what the selection holds, and the action it enables.
#[must_use]
pub fn selection_bar(
    style: Style,
    key: &'static str,
    summary: String,
    action: Option<SelectionAction<AppState>>,
    on_clear: impl Fn(&mut AppState) + 'static,
) -> El {
    ranki_components::selection_bar::<AppState>(
        style, key, summary, action, on_clear,
    )
}
