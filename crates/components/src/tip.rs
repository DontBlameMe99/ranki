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

use std::cell::RefCell;

use rune::{El, Live, PointerEvent, Spring, Tx, el};

use crate::pointer;

thread_local! {
    /// The rows of the tooltips the pointer rests on, innermost last.
    static SHOWN: RefCell<Vec<Vec<String>>> = const { RefCell::new(Vec::new()) };
    /// Where the pointer is, in window points, for the anchor that shows them.
    static AT: Live<[f32; 2]> = Live::new([0.0; 2]);
}

/// A tooltip under the pointer, for a control that explains itself on hover.
pub trait Tip {
    /// Shows `words` in a tooltip under the pointer while it rests on this control.
    ///
    /// It takes the control's pointer-move handler and adds to its hover handler, so a control
    /// takes one tip. A control inside another takes the tooltip while the pointer is on it.
    fn tip(self, words: impl Into<String>) -> El;

    /// [`Tip::tip`] with a row under the first, as a web tooltip lists a click and a drag.
    fn tip_rows(self, rows: impl IntoIterator<Item = impl Into<String>>) -> El;
}

impl Tip for El {
    fn tip(self, words: impl Into<String>) -> El {
        explain(self, [words.into()])
    }

    fn tip_rows(self, rows: impl IntoIterator<Item = impl Into<String>>) -> El {
        explain(self, rows.into_iter().map(Into::into))
    }
}

/// Puts `rows` on the control's help and records them for the anchor at the pointer.
///
/// The pointer-move handler stays installed under a finger: the move that brings a mouse back
/// runs against the tree the finger built, and it has to place the anchor under the mouse
/// before the next build restores the rest. A finger records no rows, so the anchor stays
/// empty under it, and the control keeps its own help for a screen reader.
fn explain(element: El, lines: impl IntoIterator<Item = String>) -> El {
    let rows: Vec<String> = lines.into_iter().collect();
    let Some(first) = rows.first().cloned() else {
        return element;
    };
    let hovered = rows.clone();
    // The control keeps its own help, so a screen reader still names it.
    let mut control = element.help(first);
    for row in rows.iter().skip(1) {
        control = control.help_row(row.clone());
    }
    control
        .on_pointer_move_any(|point: PointerEvent, tx: &mut Tx| {
            // Rounding a one-point anchor can move it off the pointer, so it takes two.
            let at = [
                (point.window_x - 1.0).max(0.0),
                (point.window_y - 1.0).max(0.0),
            ];
            AT.with(|live| live.set(at));
            tx.live_only();
        })
        // A control that follows its own hover keeps doing so. What a finger
        // records is dropped by the layer, which carries no words while the
        // pointer cannot hover.
        .chain_hover_change_any(move |inside, _tx| rest(&hovered, inside))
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
            let mut tooltip =
                anchor.help(rows.first().cloned().unwrap_or_default());
            for row in rows.iter().skip(1) {
                tooltip = tooltip.help_row(row.clone());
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
fn rest(rows: &[String], inside: bool) {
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

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, HelpLook, Runtime, col, el};

    use crate::theme::{Bordered, Pad, Space};

    use super::{Tip, tip_layer};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn view(_: &(), cx: &mut Cx<()>) -> El {
        cx.help_look(HelpLook::system(true).delay(0.0));
        col()
            .w(400.0)
            .h(300.0)
            .pad(Space::SECTION)
            .child(
                // A wide control with its own padding and rim: its tooltip belongs to the pointer,
                // not to its middle.
                el().key("target")
                    .w(300.0)
                    .h(60.0)
                    .pad_x(Space::BLOCK)
                    .pad_y(Space::BLOCK)
                    .rim(rune::Color::WHITE)
                    .tip("Hello"),
            )
            .child(tip_layer())
    }

    /// A resting pointer hands the anchor its words on the next build, so the tooltip opens a
    /// frame later.
    fn rest_on(rt: &mut Runtime<()>, x: f32, y: f32) {
        rt.pointer_move(x, y);
        rt.frame(0.0);
        rt.frame(0.0);
    }

    #[test]
    fn the_tooltip_opens_under_the_pointer() {
        let mut rt =
            Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let target = rt.find("target").expect("target");
        let [_, _, width, _] = rect(&rt, "target");
        let left = target.0 - width * 0.5;
        // A pointer anywhere on the control, its padded edge included, keeps the tooltip under
        // itself.
        for at in [left + 2.0, target.0, left + width - 2.0] {
            rest_on(&mut rt, at, target.1);
            let (text, rect) = rt.help_tooltip().expect("tooltip");
            assert_eq!(text, "Hello");
            assert!(
                (rect[0] + rect[2] * 0.5 - at).abs() < 1.5,
                "the tooltip is centred on the pointer at {at}: {rect:?}"
            );
            assert!(
                rect[1] > target.1 && rect[1] - target.1 < 40.0,
                "the tooltip is under the pointer: {rect:?}"
            );
        }
    }

    #[test]
    fn the_tooltip_closes_when_the_pointer_leaves_the_control() {
        let mut rt =
            Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let target = rt.find("target").expect("target");
        rest_on(&mut rt, target.0 + 60.0, target.1);
        rt.help_tooltip().expect("tooltip on the control");
        rest_on(&mut rt, 10.0, 250.0);
        assert!(rt.help_tooltip().is_none(), "the tooltip closes with it");
    }

    fn rect(rt: &Runtime<()>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .map_or_else(|| panic!("no {key}"), |element| element.rect)
    }
}
