//! Rune anchors a tooltip on the whole box of its element, in the middle of a wide row,
//! so the app mounts its own hover target at the pointer and anchors it below the cursor.

use std::borrow::Cow;
use std::cell::RefCell;

use rune::{El, Live, PointerEvent, Spring, Tx, el};

use crate::pointer;

const TIP_DROP: f32 = 12.0;

thread_local! {
    static SHOWN: RefCell<Vec<Vec<Cow<'static, str>>>> = const { RefCell::new(Vec::new()) };
    static AT: Live<[f32; 2]> = Live::new([0.0; 2]);
}

pub trait Tip {
    fn tip(self, words: impl Into<Cow<'static, str>>) -> El;

    fn tip_rows(
        self,
        rows: impl IntoIterator<Item = impl Into<Cow<'static, str>>>,
    ) -> El;
}

impl Tip for El {
    fn tip(self, words: impl Into<Cow<'static, str>>) -> El {
        explain(self, [words.into()])
    }

    fn tip_rows(
        self,
        rows: impl IntoIterator<Item = impl Into<Cow<'static, str>>>,
    ) -> El {
        explain(self, rows.into_iter().map(Into::into))
    }
}

fn explain(
    element: El,
    lines: impl IntoIterator<Item = Cow<'static, str>>,
) -> El {
    let rows: Vec<Cow<'static, str>> = lines.into_iter().collect();
    let Some(first) = rows.first().cloned() else {
        return element;
    };
    let hovered = rows.clone();
    let mut control = element.help(first.into_owned());
    for row in rows.iter().skip(1) {
        control = control.help_row(row.clone().into_owned());
    }
    control
        .on_pointer_move_any(|point: PointerEvent, tx: &mut Tx| {
            let at = [
                (point.window_x - 1.0).max(0.0),
                (point.window_y - 1.0).max(0.0),
            ];
            AT.with(|live| live.set(at));
            tx.live_only();
        })
        .on_hover_change_any(move |inside, _tx| rest(&hovered, inside))
}

#[must_use]
pub fn tip_layer() -> El {
    let at = AT.with(Clone::clone);
    let anchor = el()
        .key("tip")
        .absolute(0.0, 0.0)
        .w(2.0)
        .h(TIP_DROP + 2.0)
        .motion(Spring::NONE)
        .live_offset(&at);
    if !pointer::hovers() {
        SHOWN.with_borrow_mut(Vec::clear);
        return anchor;
    }
    match SHOWN.with_borrow(|shown| shown.last().cloned()) {
        Some(rows) => {
            let mut tooltip = anchor
                .help(rows.first().cloned().unwrap_or_default().into_owned());
            for row in rows.iter().skip(1) {
                tooltip = tooltip.help_row(row.clone().into_owned());
            }
            tooltip
        }
        None => anchor,
    }
}

fn rest(rows: &[Cow<'static, str>], inside: bool) {
    SHOWN.with_borrow_mut(|shown| {
        let found = shown.iter().rposition(|held| held == rows);
        match found {
            Some(at) if !inside => {
                shown.remove(at);
            }
            _ if inside && found != Some(shown.len().saturating_sub(1)) => {
                shown.push(rows.to_vec());
            }
            _ => {}
        }
    });
}
