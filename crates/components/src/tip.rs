//! Hover tooltips, drawn under the pointer that rests on the control.
//!
//! Rune anchors a tooltip on the whole box of the element that carries its help, so a button's
//! tooltip opens under the button. Here the control moves a two-point anchor to the pointer and
//! the help sits on the anchor, which puts the tooltip under the cursor wherever the pointer
//! entered. The anchor reaches the pointer only while the pointer is on the control, so the
//! tooltip still belongs to that control alone.
//!
//! The anchor moves through a [`Live`] offset, so a pointer crossing a control costs no view run.

use std::cell::Cell;

use rune::{El, Live, PointerEvent, Spring, Tx, el};

thread_local! {
    /// Where the pointer rested on the last control to show a tooltip, in that control's own
    /// points, so a rebuilt view keeps its tooltip under the pointer.
    static LAST: Cell<[f32; 2]> = const { Cell::new([0.0; 2]) };
}

/// A tooltip under the pointer, for a control that explains itself on hover.
pub trait Tip {
    /// Shows `text` in a tooltip under the pointer while it rests on this control.
    fn tip(self, text: impl Into<String>) -> El;
}

impl Tip for El {
    fn tip(self, words: impl Into<String>) -> El {
        let label = words.into();
        // Rounding a one-point anchor can move it off the pointer, so it takes two.
        let live = Live::new(LAST.with(Cell::get));
        let moved = live.clone();
        self.help(label.clone())
            .on_pointer_move_any(move |at: PointerEvent, tx: &mut Tx| {
                let offset = [at.x - 1.0, at.y - 1.0];
                LAST.with(|last| last.set(offset));
                moved.set(offset);
                tx.live_only();
            })
            .child(
                el().absolute(0.0, 0.0)
                    .w(2.0)
                    .h(2.0)
                    .motion(Spring::NONE)
                    .live_offset(&live)
                    .help(label),
            )
    }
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

    #[test]
    fn the_tooltip_opens_under_the_pointer() {
        let mut rt =
            Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let target = rt.find("target").expect("target");
        // A pointer near either end of the control keeps its tooltip under itself.
        for at in [target.0 - 130.0, target.0 + 130.0] {
            rt.pointer_move(at, target.1);
            rt.frame(0.0);
            let (text, rect) = rt.help_tooltip().expect("tooltip");
            assert_eq!(text, "Hello");
            assert!(
                (rect[0] + rect[2] * 0.5 - at).abs() < 1.0,
                "the tooltip is centred on the pointer at {at}: {rect:?}"
            );
            assert!(
                rect[1] > target.1 && rect[1] - target.1 < 40.0,
                "the tooltip is under the pointer: {rect:?}"
            );
        }
    }

    #[test]
    fn a_rebuilt_view_keeps_the_tooltip_under_the_pointer() {
        let mut rt =
            Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let target = rt.find("target").expect("target");
        let at = target.0 + 60.0;
        rt.pointer_move(at, target.1);
        rt.frame(0.0);
        rt.help_tooltip().expect("tooltip before the rebuild");
        rt.update(|(), _| {});
        rt.frame(0.0);
        let (_, rect) = rt.help_tooltip().expect("tooltip after the rebuild");
        assert!(
            (rect[0] + rect[2] * 0.5 - at).abs() < 1.0,
            "the tooltip stays under the pointer: {rect:?}"
        );
    }

    #[test]
    fn the_tooltip_closes_when_the_pointer_leaves_the_control() {
        let mut rt =
            Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let target = rt.find("target").expect("target");
        rt.pointer_move(target.0 + 60.0, target.1);
        rt.frame(0.0);
        rt.help_tooltip().expect("tooltip on the control");
        rt.pointer_move(10.0, 250.0);
        rt.frame(0.0);
        assert!(rt.help_tooltip().is_none(), "the tooltip closes with it");
    }
}
