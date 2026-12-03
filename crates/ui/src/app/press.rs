//! The press that opens a row's menu.

use ranki_model::Id;
use rune::{PointerButton, PointerEvent, PointerPress, Tx};

use super::State as AppState;

/// The row a table draws, so a press can say which one it landed on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RowHit(pub Id);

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
    if button != PointerButton::Secondary {
        return;
    }
    let at = press.window();
    tx.element_at_in(
        table,
        press.window_x,
        press.window_y,
        move |state: &mut AppState, picked, _tx| {
            let hit = picked.as_ref().and_then(|hit| hit.data::<RowHit>());
            let Some(RowHit(id)) = hit.copied() else {
                return;
            };
            open(state, id, at);
        },
    );
}
