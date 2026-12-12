//! The shared kit bound to Ranki's state.
//!
//! Every component comes from [`ranki_components`]. A control that records a
//! press or runs a handler needs the app's state type, which this module fixes
//! to [`AppState`], so screens name one path and no type argument.

use crate::app::State as AppState;
use ranki_components::theme::MOBILE_TOUCH_TARGET;
use ranki_components::theme::Palette;
use ranki_components::theme::Style;
use rune::{Cursor, Cx, El, Icon, Tx};
use std::borrow::Cow;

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

/// The tappable help target beside a control whose tip a finger cannot
/// hover: bound to this app's state, so a screen passes only the palette,
/// the key, and the same words its `.tip` shows. It draws nothing on a
/// hovering pointer.
#[must_use]
pub fn help_target(
    colors: Palette,
    key: impl Into<String>,
    words: impl Into<Cow<'static, str>>,
) -> El {
    ranki_components::help_target::<AppState>(colors, key, words)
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

/// A ghost icon button sized to the touch target, identified by `key` and
/// running `handler` on press.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn icon_action(
    style: Style,
    key: impl Into<String>,
    glyph: &'static Icon,
    label: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    icon_button(style, Tone::Ghost, glyph, label)
        .key(key)
        .size(MOBILE_TOUCH_TARGET, MOBILE_TOUCH_TARGET)
        .on_press_tx(handler)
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

/// A field's wrapper, which focuses its editor from a tap anywhere on itself, its label
/// included, as a web `<label>` does. A kit field names only its box, so a tap on the label
/// or the gap above it went nowhere and the field looked dead until it was tapped again.
///
/// The label keeps the arrow: only the box itself reads as text to the pointer.
#[must_use]
pub fn text_field(field: El) -> El {
    field.role("textbox").cursor(Cursor::Default)
}

/// A kit dialog body whose empty presses keep the focused field and the arrow cursor.
///
/// Kit dialogs mount a full-panel press shield that keeps focus on an empty press, but the
/// shield is a press target, so the global press cursor paints the hand over the whole panel.
/// Ranki turns that shield off with `preserve_focus_on_body_press(false)` and puts the same
/// focus keeping on the body itself, with an explicit arrow so only real controls show the hand.
#[must_use]
pub fn dialog_body(body: El) -> El {
    body.preserve_focus_on_press(true)
        .cursor(Cursor::Default)
        .on_background_press(|_: &mut AppState| {})
}

/// A control in a row lands where the row puts it. A kit field carries its own
/// layout spring, so a window that resized under one left the field and its
/// step buttons sliding after the card while the rest of the row landed.
#[must_use]
pub fn land(control: El) -> El {
    control.motion(rune::Spring::NONE)
}

/// Dialog width, height, and mobile flag for the current window: the shared
/// clamp every modal uses, reserving the phone nav bar on mobile widths.
#[expect(
    clippy::too_many_arguments,
    reason = "the window, its context, and the two caps are separate inputs"
)]
#[must_use]
pub fn dialog_size(
    state: &AppState,
    cx: &Cx<AppState>,
    max_width: f32,
    max_height: f32,
) -> (f32, f32, bool) {
    use crate::theme::{MOBILE_NAV_HEIGHT, is_mobile_width};

    let mobile = is_mobile_width(state.width);
    let reserved = if mobile { MOBILE_NAV_HEIGHT } else { 0.0 };
    let width = (state.width - 32.0).clamp(0.0, max_width);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0 - reserved).clamp(0.0, max_height);
    (width, height, mobile)
}
