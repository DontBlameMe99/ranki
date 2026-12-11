//! A row of mutually exclusive options whose selected pill slides to the pick.
//!
//! The kit's segmented control sets its pill inside a groove and rims the pill
//! itself, so a selected segment reads as a second border inside the track's.
//! Here the pill fills the box inside the track's one rim, so the selected
//! segment and the track share an edge.

use std::sync::Arc;

use ranki_motion::{animations, land};
use rune::{Cursor, El, Tx, el, row, text};

use crate::pointer;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, Palette, Rounding, TEXT_CAPTION, blend, control_border, muted_ink,
};

/// The track's height, on the same 50 point line as the kit's controls.
const HEIGHT: f32 = 50.0;
/// Room left and right of a segment's label.
const PADDING_X: Space = Space::units(5);

type Pick<S> = dyn Fn(&mut S, usize, &mut Tx) + 'static;

/// A radio group with one focusable segment per label.
pub struct Segmented<S: 'static> {
    key: &'static str,
    name: &'static str,
    labels: Vec<String>,
    selected: Option<usize>,
    pick: Option<Arc<Pick<S>>>,
}

impl<S: 'static> Segmented<S> {
    /// A group keyed `key` and named `name` for assistive technology, with the
    /// label at `selected` picked.
    #[expect(
        clippy::too_many_arguments,
        reason = "a group is its key, name, labels, and pick"
    )]
    #[must_use]
    pub fn new<N: AsRef<str>>(
        key: &'static str,
        name: &'static str,
        labels: &[N],
        selected: Option<usize>,
    ) -> Self {
        Self {
            key,
            name,
            labels: labels
                .iter()
                .map(|label| label.as_ref().to_owned())
                .collect(),
            selected,
            pick: None,
        }
    }

    /// Runs when a segment is picked, with the label's index.
    #[must_use]
    pub fn on_pick(
        mut self,
        pick: impl Fn(&mut S, usize, &mut Tx) + 'static,
    ) -> Self {
        self.pick = Some(Arc::new(pick));
        self
    }

    /// The track, its pill, and its segments. The pill carries from one
    /// segment to the next on the app's settle animation, or at once when
    /// animations are off.
    #[expect(
        clippy::excessive_nesting,
        reason = "a segment is its row, its ink, and its states in one chain"
    )]
    #[must_use]
    pub fn build(self, colors: Palette) -> El {
        let spring = land(animations().settle, pointer::animations());
        let count = self.labels.len().max(1);
        let mut track = row()
            .key(self.key)
            .role("radiogroup")
            .label(self.name)
            .focus_group()
            .h(HEIGHT)
            .rounded(Rounding::Control)
            .center_y()
            .fill(colors.mantle)
            .rim(control_border(colors))
            .border_layout()
            .gap_by(Space::NONE)
            .equal_columns(count);
        if let Some(selected) = self.selected {
            track = track.child(
                el().key("indicator")
                    .grid_cell(selected)
                    .h_full()
                    .rounded(Rounding::Control)
                    .fill(colors.surface0)
                    .motion(spring)
                    .a11y_hidden(),
            );
        }
        for (index, label) in self.labels.iter().enumerate() {
            let picked = self.selected == Some(index);
            let ink = if picked {
                colors.text
            } else {
                muted_ink(colors)
            };
            let mut segment = row()
                .key(format!("segment{index}"))
                .role("radio")
                .label(label.clone())
                .focusable(true)
                .focus_selected(picked)
                .position_in_set(index.saturating_add(1), count)
                .grid_cell(index)
                .shrink()
                .h_full()
                .pad_x(PADDING_X)
                .center()
                .rounded(Rounding::Control)
                .cursor(Cursor::Pointer)
                .focus_ring(2.0, -2.0, colors.mauve)
                .child(
                    text(label)
                        .font(TEXT_CAPTION)
                        .color(ink)
                        .truncate()
                        .help_when_truncated(label.clone())
                        .a11y_hidden(),
                );
            // A pointer light stays under the pill's surface0, so a hovered
            // label never reads as the picked one.
            if !picked {
                let hover = blend(colors.mantle, colors.surface0, 0.5);
                segment = pointer::land_press(
                    pointer::watch::<S>(segment).press_fill(
                        pointer::press_fill(
                            hover,
                            blend(colors.mantle, colors.surface1, 0.5),
                        ),
                    ),
                );
                if pointer::hovers() {
                    segment = segment.hover_fill(hover);
                }
            }
            if let Some(callback) = self.pick.clone() {
                segment =
                    segment.on_press_tx(move |state: &mut S, tx: &mut Tx| {
                        callback(state, index, tx);
                    });
            }
            track = track.child(segment);
        }
        track
    }
}
