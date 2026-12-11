//! Hover tooltips, drawn under the pointer that rests on the control.
//!
//! Rune anchors a tooltip on the whole box of the element that carries its help, so a wide row's
//! tooltip opens in the middle of the row, away from the pointer that found it. Here the app
//! mounts one anchor at the pointer instead ([`layer`]): a control that explains itself records
//! where the pointer rests on it and the words to show, and the anchor carries those words. It
//! sits above the screens and their dialogs, so the tooltip opens under the cursor wherever the
//! pointer is, and still only while it rests on a control.
//!
//! The anchor follows the pointer through a [`Live`] offset, so moving across a control costs no
//! view run. No control gains or loses a child on hover, which would shift the paint of its own
//! content for a frame.

use std::borrow::Cow;
use std::cell::RefCell;

use rune::{El, Live, PointerEvent, Spring, Tx, el};

use crate::pointer;

/// Points the anchor sits below the pointer hotspot, so the tooltip box opens under the
/// cursor arrow instead of clipping into its tail, which extends below the hotspot.
const TIP_DROP: f32 = 12.0;

thread_local! {
    /// The rows of the tooltips the pointer rests on, innermost last.
    static SHOWN: RefCell<Vec<Vec<Cow<'static, str>>>> = const { RefCell::new(Vec::new()) };
    /// Where the pointer is, in window points, for the anchor that shows them.
    static AT: Live<[f32; 2]> = Live::new([0.0; 2]);
}

/// A tooltip under the pointer, for a control that explains itself on hover.
pub trait Tip {
    /// Shows `words` in a tooltip under the pointer while it rests on this control.
    ///
    /// It takes the control's pointer-move handler and adds to its hover handler, so a control
    /// takes one tip. A control inside another takes the tooltip while the pointer is on it.
    fn tip(self, words: impl Into<Cow<'static, str>>) -> El;

    /// [`Tip::tip`] with a row under the first, as a web tooltip lists a click and a drag.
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

/// Puts `rows` on the control's help and records them for the anchor at the pointer.
///
/// The pointer-move handler stays installed under a finger: the move that brings a mouse back
/// runs against the tree the finger built, and it has to place the anchor under the mouse
/// before the next build restores the rest. A finger records no rows, so the anchor stays
/// empty under it, and the control keeps its own help for a screen reader.
fn explain(
    element: El,
    lines: impl IntoIterator<Item = Cow<'static, str>>,
) -> El {
    let rows: Vec<Cow<'static, str>> = lines.into_iter().collect();
    let Some(first) = rows.first().cloned() else {
        return element;
    };
    let hovered = rows.clone();
    // The control keeps its own help, so a screen reader still names it.
    let mut control = element.help(first.into_owned());
    for row in rows.iter().skip(1) {
        control = control.help_row(row.clone().into_owned());
    }
    control
        .on_pointer_move_any(|point: PointerEvent, tx: &mut Tx| {
            // Rounding a one-point anchor can move it off the pointer, so it takes two.
            let at = [
                (point.window_x - 1.0).max(0.0),
                (point.window_y + TIP_DROP - 1.0).max(0.0),
            ];
            AT.with(|live| live.set(at));
            tx.live_only();
        })
        // A control that follows its own hover keeps doing so. What a finger
        // records is dropped by the layer, which carries no words while the
        // pointer cannot hover.
        .on_hover_change_any(move |inside, _tx| rest(&hovered, inside))
}

/// The tooltip under the pointer: one anchor for the window, above its screens and dialogs.
///
/// Without this, a control's tooltip opens under the control's own box. Mount it last in the
/// window's root, after every screen and overlay.
#[must_use]
pub fn tip_layer() -> El {
    let at = AT.with(Clone::clone);
    let anchor = el()
        .key("tip")
        .absolute(0.0, 0.0)
        .w(2.0)
        .h(2.0)
        .motion(Spring::NONE)
        .live_offset(&at);
    // A finger shows no tooltip under the pointer, and the hover a mouse left
    // behind must not reopen under it.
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

/// Records that the pointer reached, or left, the control that explains itself with `rows`.
///
/// The innermost control the pointer is on keeps the tooltip: a row's count names its own help
/// while the row's own help waits under it.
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
