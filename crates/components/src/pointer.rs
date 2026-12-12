//! What the window's pointer can do, as Rune reports it.
//!
//! Rune paints a control's pressed look for a press of any button, so a
//! right-click darkens whatever row or button sits under the pointer even where
//! the app ignores that button. A control here acts on the primary button alone:
//! the others open a menu, or nothing. The pressed look belongs to the button
//! that does something, so a press of the others keeps the hover fill.
//!
//! Rune skips observers behind an open modal, so every control that paints a
//! press look records the press itself: a dialog's buttons are members of their
//! own modal, and a press anywhere else in the window reaches the control too.
//! A button pressed while another is held reports nothing, so that click keeps
//! the hover fill.
//!
//! A finger presses but never hovers. Rune still lights the element under a
//! touch and records it as hovered, so the app asks here whether the pointer
//! hovers before it paints a hover look or opens a tooltip under the pointer.

use std::cell::Cell;

use rune::{Color, El, PointerButton};

thread_local! {
    /// The press the window holds now is the primary button's.
    static PRIMARY: Cell<bool> = const { Cell::new(true) };
    /// Whether the window's primary pointer can hover, which a finger cannot.
    static HOVERS: Cell<bool> = const { Cell::new(true) };
    /// Whether the app's animations play, as the shell records it each frame.
    static ANIMATIONS: Cell<bool> = const { Cell::new(true) };
    /// Whether the window is at a phone width, as the shell records it each
    /// frame.
    static TOUCH_UI: Cell<bool> = const { Cell::new(false) };
}

/// Records the button that just went down in the window.
pub fn press(button: PointerButton) {
    PRIMARY.set(button == PointerButton::Primary);
}

/// Records whether the window's primary pointer can hover, as Rune's
/// `Cx::hover_none` reports it: a finger, and a fine pointer on a host without
/// hover, cannot.
pub fn set_hovers(on: bool) {
    HOVERS.set(on);
}

/// Whether the primary pointer can hover. A finger cannot: it presses, and its
/// press is the only feedback a control shows it.
pub fn hovers() -> bool {
    HOVERS.with(Cell::get)
}

/// Records whether the window sits at a phone width, as the shell's width
/// helper reports it.
pub fn set_touch_ui(on: bool) {
    TOUCH_UI.set(on);
}

/// Whether help targets show: a finger cannot hover at all, and a phone
/// width is drawn for a finger even when a mouse sits in the window, so a
/// control there carries the same words in a target a tap opens.
#[must_use]
pub fn shows_help() -> bool {
    !hovers() || TOUCH_UI.with(Cell::get)
}

/// Records whether the app's animations play, as the shell reads it each frame:
/// the window's own choice, else the desktop's. Components that carry their own
/// motion curves read it here, where no ancestor can land them at once.
pub fn set_animations(on: bool) {
    ANIMATIONS.set(on);
}

/// Whether the app's animations play.
pub fn animations() -> bool {
    ANIMATIONS.with(Cell::get)
}

/// Lands `el`'s press at once when animations are off. A press track takes its
/// curves from the pressed element alone, so no ancestor's instant landing
/// reaches it: a control that paints its own press fill calls this on itself.
#[must_use]
pub fn land_press(el: El) -> El {
    if animations() {
        el
    } else {
        el.press_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
    }
}

/// Makes `el` and its controls record the button of every press that lands on
/// them, before Rune builds the frame that paints the press.
#[must_use]
pub fn watch<S: 'static>(el: El) -> El {
    el.on_any_press(|_: &mut S, button, _press, _tx| press(button))
}

/// The fill a control shows while a press is held: `press` for the primary
/// button, `hover` for a right or middle click, which presses nothing.
pub fn press_fill(hover: Color, press: Color) -> Color {
    if PRIMARY.with(Cell::get) {
        press
    } else {
        hover
    }
}
