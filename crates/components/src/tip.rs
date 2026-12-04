//! Hover tooltips, drawn under the pointer that rests on the control.
//!
//! Rune anchors a tooltip on the whole box of the element that carries its help, so a button's
//! tooltip opens under the button. Here the control moves a two-point anchor to the pointer and
//! the help sits on the anchor, which puts the tooltip under the cursor wherever the pointer
//! entered. The anchor reaches the pointer only while the pointer is on the control, so the
//! tooltip still belongs to that control alone. It starts at the control's corner, so a view
//! rebuilt while the pointer rests falls back to the control's own help until the pointer moves.
//!
//! The anchor moves through a [`Live`] offset, so a pointer crossing a control costs no view run.

use rune::{El, Live, PointerEvent, Spring, Tx, el};

/// A tooltip under the pointer, for a control that explains itself on hover.
pub trait Tip {
    /// Shows `text` in a tooltip under the pointer while it rests on this control. It takes the
    /// control's pointer-move handler.
    fn tip(self, text: impl Into<String>) -> El;
}

impl Tip for El {
    fn tip(self, words: impl Into<String>) -> El {
        let label = words.into();
        // Rounding a one-point anchor can move it off the pointer, so it takes two.
        let live = Live::new([0.0; 2]);
        let moved = live.clone();
        self.help(label.clone())
            .on_pointer_move_any(move |at: PointerEvent, tx: &mut Tx| {
                let offset = [(at.x - 1.0).max(0.0), (at.y - 1.0).max(0.0)];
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
        let [_, _, width, _] = rect(&rt, "target");
        let left = target.0 - width * 0.5;
        // A pointer anywhere on the control, its padded edge included, keeps the tooltip under
        // itself.
        for at in [left + 2.0, target.0, left + width - 2.0] {
            rt.pointer_move(at, target.1);
            rt.frame(0.0);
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
        rt.pointer_move(target.0 + 60.0, target.1);
        rt.frame(0.0);
        rt.help_tooltip().expect("tooltip on the control");
        rt.pointer_move(10.0, 250.0);
        rt.frame(0.0);
        assert!(rt.help_tooltip().is_none(), "the tooltip closes with it");
    }

    /// A control's tooltip hangs from a two-point anchor of its own, which stays inside it.
    #[test]
    fn an_anchor_stays_on_its_own_control() {
        let mut rt =
            Runtime::new((), view, (400.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let [x, y, width, height] = rect(&rt, "target");
        let anchor = rt
            .elements()
            .into_iter()
            .find(|element| {
                element.help.as_deref() == Some("Hello")
                    && element.rect[2] < width
            })
            .expect("the tooltip's anchor");
        assert!(
            anchor.rect[0] >= x && anchor.rect[0] + anchor.rect[2] <= x + width
        );
        assert!(
            anchor.rect[1] >= y
                && anchor.rect[1] + anchor.rect[3] <= y + height
        );
    }

    fn rect(rt: &Runtime<()>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .map_or_else(|| panic!("no {key}"), |element| element.rect)
    }
}
