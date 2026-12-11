//! The press that opens a row's menu.

use ranki_model::Id;
use rune::{Picked, PointerButton, PointerEvent, PointerPress, Tx};

use super::State as AppState;

/// The row a table draws, so a press can say which one it landed on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RowHit(pub Id);

/// A deck row a table draws, so a press can say which deck it landed on. A
/// table holding card rows and deck rows routes each press by its tag, so a
/// deck press never opens a card menu.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DeckRowHit(pub Id);

/// Runs `open` when a secondary press landed on the row tagged [`RowHit`].
///
/// [`El::on_any_press`](rune::El::on_any_press) hears presses anywhere in the
/// window, and a row a table scrolled out of its viewport keeps a box where the
/// page now shows something else, so the press is picked against `table`'s
/// drawn rows instead of measured against the row's own box. Picking inside the
/// table also keeps anything drawn over the page, a toast as it fades, from
/// answering for the row it covers.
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

/// Runs `open` when a secondary press landed on the deck row tagged
/// [`DeckRowHit`]. The pick works as [`on_row`] does.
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
