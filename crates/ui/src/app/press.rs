use ranki_model::Id;
use rune::{Picked, PointerButton, PointerEvent, PointerPress, Tx};

use super::State as AppState;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RowHit(pub Id);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DeckRowHit(pub Id);

#[expect(
    clippy::too_many_arguments,
    reason = "the press and the button it came from arrive as they are"
)]
pub fn on_row(
    tx: &mut Tx,
    table: &str,
    button: PointerButton,
    press: PointerEvent,
    open: impl FnOnce(&mut AppState, Id, PointerPress) + 'static,
) {
    on_tagged(tx, table, button, press, |hit: &RowHit| hit.0, open);
}

#[expect(
    clippy::too_many_arguments,
    reason = "the press and the button it came from arrive as they are"
)]
pub fn on_deck_row(
    tx: &mut Tx,
    table: &str,
    button: PointerButton,
    press: PointerEvent,
    open: impl FnOnce(&mut AppState, Id, PointerPress) + 'static,
) {
    on_tagged(tx, table, button, press, |hit: &DeckRowHit| hit.0, open);
}

#[expect(
    clippy::too_many_arguments,
    reason = "the press and the button it came from arrive as they are"
)]
fn on_tagged<T: Copy + 'static>(
    tx: &mut Tx,
    table: &str,
    button: PointerButton,
    press: PointerEvent,
    id_of: fn(&T) -> Id,
    open: impl FnOnce(&mut AppState, Id, PointerPress) + 'static,
) {
    if button != PointerButton::Secondary {
        return;
    }
    let at = press.window();
    tx.element_at_in(
        table,
        press.window_x,
        press.window_y,
        move |state: &mut AppState, picked: Option<Picked>, _tx| {
            let found =
                picked.as_ref().and_then(|hit| hit.data::<T>()).map(id_of);
            let Some(id) = found else {
                return;
            };
            open(state, id, at);
        },
    );
}
