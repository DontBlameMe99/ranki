use ranki_model::Id;
use rune::{Picked, PointerButton, PointerEvent, PointerPress, Tx};

use super::State as AppState;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RowHit(pub Id);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DeckRowHit(pub Id);

#[derive(Clone, Copy)]
pub struct TablePress<'a> {
    pub table: &'a str,
    pub button: PointerButton,
    pub press: PointerEvent,
}

struct TaggedPress<'a, T, F> {
    press: TablePress<'a>,
    id_of: fn(&T) -> Id,
    open: F,
}

pub fn on_row(
    tx: &mut Tx,
    press: TablePress<'_>,
    open: impl FnOnce(&mut AppState, Id, PointerPress) + 'static,
) {
    on_tagged(
        tx,
        TaggedPress {
            press,
            id_of: |hit: &RowHit| hit.0,
            open,
        },
    );
}

pub fn on_deck_row(
    tx: &mut Tx,
    press: TablePress<'_>,
    open: impl FnOnce(&mut AppState, Id, PointerPress) + 'static,
) {
    on_tagged(
        tx,
        TaggedPress {
            press,
            id_of: |hit: &DeckRowHit| hit.0,
            open,
        },
    );
}

fn on_tagged<T: Copy + 'static, F>(tx: &mut Tx, request: TaggedPress<'_, T, F>)
where
    F: FnOnce(&mut AppState, Id, PointerPress) + 'static,
{
    let table = request.press.table;
    let button = request.press.button;
    let press = request.press.press;
    let id_of = request.id_of;
    let open = request.open;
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
