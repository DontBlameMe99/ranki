//! Hover tooltips, drawn under the pointer that rests on the control.
//!
//! Rune anchors a tooltip on the whole box of the element that carries its help, so a button's
//! tooltip opens under the button. Here the control carries a two-point anchor that follows the
//! pointer and holds the help instead, which puts the tooltip under the cursor wherever the
//! pointer entered. The anchor is there only while the pointer rests on that control, so the
//! tooltip belongs to the control alone and a frame with no tooltip on it costs nothing. It is
//! the control's last child, so a tip goes on after the control's children: one added after the
//! tip would change slots when the pointer arrives, and the runtime animates that change.
//!
//! The anchor follows the pointer through a [`Live`] offset, so a pointer crossing a control
//! costs no view run. Every control that explains itself with the same words mounts an anchor
//! while any of them is hovered; they all carry that same tooltip, so whichever the pointer
//! reaches shows it.

use std::cell::RefCell;

use rune::{El, Live, PointerEvent, Spring, Tx, el};

thread_local! {
    /// The words of the tooltip the pointer rests on, if any.
    static SHOWN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Where the pointer rests on that control, in its own points, for its anchor.
    static AT: Live<[f32; 2]> = Live::new([0.0; 2]);
}

/// A tooltip under the pointer, for a control that explains itself on hover.
pub trait Tip {
    /// Shows `words` in a tooltip under the pointer while it rests on this control.
    ///
    /// It takes the control's pointer-move handler and adds to its hover handler, so a control
    /// takes one tip. Add it after the control's children, which keep their slots as the anchor
    /// comes and goes.
    fn tip(self, words: impl Into<String>) -> El;
}

impl Tip for El {
    fn tip(self, words: impl Into<String>) -> El {
        let label = words.into();
        let hovered = label.clone();
        // The control keeps its own help, so the tooltip still names it while the anchor mounts
        // and to a screen reader that reads the control.
        let target = self
            .help(label.clone())
            .on_pointer_move_any(|point: PointerEvent, tx: &mut Tx| {
                // Rounding a one-point anchor can move it off the pointer, so it takes two.
                let at = [(point.x - 1.0).max(0.0), (point.y - 1.0).max(0.0)];
                AT.with(|live| live.set(at));
                tx.live_only();
            })
            // A control that follows its own hover keeps doing so.
            .chain_hover_change_any(move |inside, _tx| rest(&hovered, inside));
        if rested(&label) {
            let at = AT.with(Clone::clone);
            target.child(
                el().absolute(0.0, 0.0)
                    .w(2.0)
                    .h(2.0)
                    .motion(Spring::NONE)
                    .live_offset(&at)
                    .help(label),
            )
        } else {
            target
        }
    }
}

/// Records that the pointer reached, or left, the control that explains itself with `words`.
///
/// A control that leaves after another arrived keeps the newer tooltip.
fn rest(words: &str, inside: bool) {
    SHOWN.with_borrow_mut(|shown| {
        let mine = shown.as_deref() == Some(words);
        if inside {
            *shown = Some(words.to_owned());
        } else if mine {
            *shown = None;
        }
    });
}

/// Whether the pointer rests on the control that explains itself with `words`.
fn rested(words: &str) -> bool {
    SHOWN.with_borrow(|shown| shown.as_deref() == Some(words))
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, HelpLook, Runtime, col, el};

    use crate::theme::{Bordered, Pad, Space};

    use super::Tip;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn view(_: &(), cx: &mut Cx<()>) -> El {
        cx.help_look(HelpLook::system(true).delay(0.0));
        col().w(400.0).h(300.0).pad(Space::SECTION).child(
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
    }

    /// A resting pointer mounts the anchor on the next build, so the tooltip opens a frame later.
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
