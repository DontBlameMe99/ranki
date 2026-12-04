//! The shared kit bound to Ranki's state.
//!
//! Every component comes from [`ranki_components`]. A control that records a
//! press or runs a handler needs the app's state type, which this module fixes
//! to [`AppState`], so screens name one path and no type argument.

use crate::app::State as AppState;
use ranki_components::theme::Style;
use rune::{El, Icon, Tx};

pub use ranki_components::*;

/// A scrolling page bound to this app's state.
pub type Page = ranki_components::Page<AppState>;

/// A modal dialog bound to this app's state.
pub type Modal = ranki_components::Modal<AppState>;

/// A row of exclusive options bound to this app's state.
pub type Segmented = ranki_components::Segmented<AppState>;

/// The one search bar, bound to this app's state.
pub type SearchBar<'a> = ranki_components::SearchBar<'a, AppState>;

/// An action button with a leading icon, `label` wide.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn button(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    ranki_components::button::<AppState>(style, tone, glyph, label)
}

/// The quiet action in a screen's header: an icon, `label`, and key `key`.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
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
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn dialog_button(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    key: impl Into<String>,
    label: impl Into<String>,
    keycap: Option<&'static str>,
) -> El {
    ranki_components::dialog_button::<AppState>(
        style, tone, glyph, key, label, keycap,
    )
}

/// A square icon-only control, named for assistive technology and its tooltip.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn icon_button(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    ranki_components::icon_button::<AppState>(style, tone, glyph, label)
}

/// A square icon-only control at the size the caller picks.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "an icon control is its style, tone, glyph, size, mark, and label"
)]
pub fn icon_button_sized(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    target: f32,
    glyph_size: f32,
    label: impl Into<String>,
) -> El {
    ranki_components::icon_button_sized::<AppState>(
        style, tone, glyph, target, glyph_size, label,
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

/// A bar above a list: what the selection holds, and the action it enables.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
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
