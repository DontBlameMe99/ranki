//! Rune paints a pressed look for any button and marks a touched element hovered, so
//! controls here act on the primary button alone and gate hover on pointer type.
//! Rune skips observers behind an open modal, so `watch` records presses per control.

use std::cell::Cell;

use rune::{Color, El, PointerButton};

thread_local! {
    static PRIMARY: Cell<bool> = const { Cell::new(true) };
    static HOVERS: Cell<bool> = const { Cell::new(true) };
    static ANIMATIONS: Cell<bool> = const { Cell::new(true) };
}

pub fn press(button: PointerButton) {
    PRIMARY.set(button == PointerButton::Primary);
}

pub fn set_hovers(on: bool) {
    HOVERS.set(on);
}

pub fn hovers() -> bool {
    HOVERS.with(Cell::get)
}

pub fn primary() -> bool {
    PRIMARY.with(Cell::get)
}

pub fn set_animations(on: bool) {
    ANIMATIONS.set(on);
}

pub fn animations() -> bool {
    ANIMATIONS.with(Cell::get)
}

#[must_use]
pub fn land_press(el: El) -> El {
    if animations() {
        el
    } else {
        el.press_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
    }
}

#[must_use]
pub fn watch<S: 'static>(el: El) -> El {
    el.on_any_press(|_: &mut S, button, _press, _tx| press(button))
}

pub fn press_fill(hover: Color, press: Color) -> Color {
    if PRIMARY.with(Cell::get) {
        press
    } else {
        hover
    }
}
