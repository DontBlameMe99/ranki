//! Which button the pointer holds, as Rune reports it.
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

use std::cell::Cell;

use rune::{Color, El, PointerButton};

thread_local! {
    /// Whether the press the window holds now is the primary button's.
    static PRIMARY: Cell<bool> = const { Cell::new(true) };
}

/// Records the button that just went down in the window.
pub fn press(button: PointerButton) {
    PRIMARY.set(button == PointerButton::Primary);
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

#[cfg(test)]
mod tests {
    use super::{press, press_fill};
    use rune::{Color, PointerButton};

    const HOVER: Color = Color::BLACK;
    const PRESS: Color = Color::WHITE;

    #[test]
    fn only_the_primary_button_shows_the_pressed_fill() {
        press(PointerButton::Primary);
        assert_eq!(press_fill(HOVER, PRESS), PRESS);
        for button in [
            PointerButton::Secondary,
            PointerButton::Middle,
            PointerButton::Back,
        ] {
            press(button);
            assert_eq!(press_fill(HOVER, PRESS), HOVER, "{button:?}");
        }
    }
}
