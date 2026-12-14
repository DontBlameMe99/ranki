use std::sync::Arc;

use ranki_motion::{animations, land};
use rune::{Cursor, El, Tx, el, row, text};

use crate::pointer;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, Palette, Rounding, TEXT_CAPTION, blend, control_border, muted_ink,
};

const HEIGHT: f32 = 50.0;
const PADDING_X: Space = Space::units(5);

type Pick<S> = dyn Fn(&mut S, usize, &mut Tx) + 'static;

pub struct Segmented<S: 'static> {
    key: &'static str,
    name: &'static str,
    labels: Vec<String>,
    selected: Option<usize>,
    pick: Option<Arc<Pick<S>>>,
}

impl<S: 'static> Segmented<S> {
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

    #[must_use]
    pub fn on_pick(
        mut self,
        pick: impl Fn(&mut S, usize, &mut Tx) + 'static,
    ) -> Self {
        self.pick = Some(Arc::new(pick));
        self
    }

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
