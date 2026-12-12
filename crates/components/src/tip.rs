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

use rune::{
    Cursor, El, Live, PointerEvent, Spring, TextStyle, Tx, col, el, row, text,
};

use crate::pointer;
use crate::theme::{Bordered, Pad, Palette, Rounding, Space, Style};

/// Points the anchor sits below the pointer hotspot, so the tooltip box opens under the
/// cursor arrow instead of clipping into its tail, which extends below the hotspot.
const TIP_DROP: f32 = 12.0;

thread_local! {
    /// The rows of the tooltips the pointer rests on, innermost last.
    static SHOWN: RefCell<Vec<Vec<Cow<'static, str>>>> = const { RefCell::new(Vec::new()) };
    /// Where the pointer is, in window points, for the anchor that shows them.
    static AT: Live<[f32; 2]> = Live::new([0.0; 2]);
    /// The words a tapped help target opened on touch, drawn by [`tip_layer`]
    /// until the next press beside the panel closes it.
    static TAPPED: RefCell<Option<Vec<Cow<'static, str>>>> = const { RefCell::new(None) };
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

/// The tappable help target for a control that explains itself with
/// [`Tip::tip`]: a small round `?` a finger can press.
///
/// Where help shows ([`pointer::shows_help`]) it draws the same words the tooltip shows
/// on a mouse, in a panel at the press (see [`tip_layer`]). Where help does not show
/// it draws nothing, so a screen places one beside every control
/// whose tip matters on touch and the desktop keeps only the hover. Pair it
/// with the control's own `.tip(words)`: one set of words serves both.
#[must_use]
pub fn help_target<S: 'static>(
    colors: Palette,
    key: impl Into<String>,
    words: impl Into<Cow<'static, str>>,
) -> El {
    if !pointer::shows_help() {
        return el();
    }
    let help_rows: Vec<Cow<'static, str>> = vec![words.into()];
    let first = help_rows.first().cloned().unwrap_or_default().into_owned();
    row()
        .key(key)
        .role("button")
        .label(format!("Help. {first}"))
        .w(HELP_TARGET)
        .h(HELP_TARGET)
        .items_center()
        .justify_center()
        .rounded(Rounding::Pill)
        .fill(colors.surface0)
        .rim(colors.surface1)
        .cursor(Cursor::Pointer)
        .child(
            text("?")
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.subtext),
        )
        // The press handler takes the press, so the control under the target
        // never acts on it, and opens the panel where the press landed. A
        // keyboard press has no point, so the panel opens at the last one.
        .on_press_tx({
            let pressed = help_rows.clone();
            move |_state: &mut S, tx| {
                tx.press_point().inspect(record_press);
                TAPPED.with(|tapped| tapped.replace(Some(pressed.clone())));
            }
        })
}

/// Records where a press landed, so the panel it opened draws there.
fn record_press(press: &PointerEvent) {
    AT.with(|live| {
        live.set([
            (press.window_x - 1.0).max(0.0),
            (press.window_y + TIP_DROP - 1.0).max(0.0),
        ]);
    });
}

/// How wide and tall the round help target is: under a finger's reach, over
/// the 28 points a caption takes, so the `?` reads as a button, not a glyph.
const HELP_TARGET: f32 = 32.0;

/// How wide the touch help panel is, the same width the hover tooltip caps
/// at in [`crate::tooltip_look`].
const HELP_PANEL_WIDTH: f32 = 260.0;

fn clear_tapped() {
    TAPPED.with(|tapped| tapped.replace(None));
}

fn tapped() -> Option<Vec<Cow<'static, str>>> {
    TAPPED.with_borrow(Clone::clone)
}

/// The height a touch help panel takes for `rows`, at the tooltip's line
/// height and padding, so the layer can open it above the press when it
/// would fall off the bottom of the window.
fn help_height(rows: &[Cow<'static, str>]) -> f32 {
    // At 13 points a line of the 244 points inside the panel holds about 36
    // characters. Overreading the lines only moves the panel a row up.
    let lines: usize = rows
        .iter()
        .map(|row| row.chars().count().div_ceil(36).max(1))
        .sum();
    let gap = 2.0
        * f32::from(
            u16::try_from(rows.len().saturating_sub(1)).unwrap_or(u16::MAX),
        );
    #[expect(
        clippy::cast_precision_loss,
        reason = "a line count fits easily in a float"
    )]
    let text = lines as f32 * 18.0;
    text + gap + 2.0 * Space::INLINE.px() + 4.0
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
///
/// On a pointer that cannot hover, the anchor instead carries the panel a tapped
/// [`help_target`] opened: the same words in the tooltip's look, over a backdrop
/// whose press closes it. `width` and `height` are the window's, so the panel
/// stays on screen at either edge.
#[must_use]
pub fn tip_layer<S: 'static>(style: Style, width: f32, height: f32) -> El {
    if pointer::shows_help()
        && let Some(rows) = tapped()
    {
        return touch_panel::<S>(style, width, height, &rows);
    }
    if pointer::hovers() {
        // A mouse back must not reopen a panel a finger opened.
        clear_tapped();
        return SHOWN.with_borrow(|shown| {
            shown
                .last()
                .map_or_else(hover_anchor, |rows| hover_tooltip(rows))
        });
    }
    // A finger shows no tooltip under the pointer, and the hover a mouse left
    // behind must not reopen under it.
    SHOWN.with_borrow_mut(Vec::clear);
    hover_anchor()
}

/// The two-point anchor a hover tooltip hangs from, at the recorded pointer.
fn hover_anchor() -> El {
    let at = AT.with(Clone::clone);
    el().key("tip")
        .absolute(0.0, 0.0)
        .w(2.0)
        .h(2.0)
        .motion(Spring::NONE)
        .live_offset(&at)
}

/// The anchor carrying `rows` as its help, so the tooltip draws under the
/// recorded pointer.
fn hover_tooltip(rows: &[Cow<'static, str>]) -> El {
    let mut tooltip = hover_anchor()
        .help(rows.first().cloned().unwrap_or_default().into_owned());
    for row in rows.iter().skip(1) {
        tooltip = tooltip.help_row(row.clone().into_owned());
    }
    tooltip
}

/// The words a tapped help target opened, drawn at the press that opened them.
///
/// The backdrop covers the window under the panel, so the next press anywhere
/// lands on it and closes the panel instead of reaching the control beneath.
#[expect(
    clippy::too_many_arguments,
    reason = "a panel is its style, window size, and words"
)]
fn touch_panel<S: 'static>(
    style: Style,
    width: f32,
    height: f32,
    rows: &[Cow<'static, str>],
) -> El {
    let colors = style.colors;
    let backdrop = el()
        .key("touch-help-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .cursor(Cursor::Default)
        .on_background_press(|_state: &mut S| clear_tapped());
    let at = AT.with(Live::get);
    let panel_height = help_height(rows);
    let x = (at[0] - 1.0)
        .min((width - HELP_PANEL_WIDTH - 8.0).max(0.0))
        .max(8.0);
    let below = at[1] + panel_height + 8.0 <= height;
    let y = if below {
        at[1]
    } else {
        (at[1] - panel_height - 2.0 * TIP_DROP).max(8.0)
    };
    let mut panel = col()
        .key("touch-help-panel")
        .absolute(x, y)
        .w(HELP_PANEL_WIDTH)
        .pad_x(Space::GROUP)
        .pad_y(Space::INLINE)
        .gap(2.0)
        .rounded(Rounding::Control)
        .fill(colors.mantle)
        .rim(colors.surface1);
    for row in rows {
        panel = panel.child(
            text(row.clone().into_owned())
                .font(TextStyle::new(13.0, 500.0).lh(18.0))
                .color(colors.text)
                .wrap(),
        );
    }
    col()
        .key("touch-help")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .children([backdrop, panel])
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
