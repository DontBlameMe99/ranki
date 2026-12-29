use std::sync::Arc;

use ranki_motion::{animations, land};
use rune::{Color, Cursor, El, Spring, Tx, el, row, text};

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
    #[must_use]
    pub fn new<N: AsRef<str>>(
        key: &'static str,
        name: &'static str,
        labels: &[N],
    ) -> Self {
        Self {
            key,
            name,
            labels: labels
                .iter()
                .map(|label| label.as_ref().to_owned())
                .collect(),
            selected: None,
            pick: None,
        }
    }

    #[must_use]
    pub const fn selected(mut self, selected: Option<usize>) -> Self {
        self.selected = selected;
        self
    }

    #[must_use]
    pub fn on_pick(
        mut self,
        pick: impl Fn(&mut S, usize, &mut Tx) + 'static,
    ) -> Self {
        self.pick = Some(Arc::new(pick));
        self
    }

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
            .equal_columns(count)
            .shrink();
        if let Some(selected) = self.selected {
            track = track.child(indicator(selected, colors, spring));
        }
        for (index, label) in self.labels.iter().enumerate() {
            let segment = Segment {
                index,
                count,
                label,
                colors,
                picked: self.selected == Some(index),
                pick: self.pick.clone(),
            };
            track = track.child(segment.build());
        }
        track
    }
}

fn indicator(selected: usize, colors: Palette, spring: Spring) -> El {
    el().key("indicator")
        .grid_cell(selected)
        .h_full()
        .rounded(Rounding::Control)
        .fill(colors.surface0)
        .motion(spring)
        .a11y_hidden()
}

struct Segment<'a, S: 'static> {
    index: usize,
    count: usize,
    label: &'a str,
    colors: Palette,
    picked: bool,
    pick: Option<Arc<Pick<S>>>,
}

impl<S: 'static> Segment<'_, S> {
    fn build(self) -> El {
        let base = self.frame();
        let styled = if self.picked { base } else { self.hover(base) };
        self.bind(styled)
    }

    fn ink(&self) -> Color {
        if self.picked {
            self.colors.text
        } else {
            muted_ink(self.colors)
        }
    }

    fn frame(&self) -> El {
        row()
            .key(format!("segment{}", self.index))
            .role("radio")
            .label(self.label.to_owned())
            .focusable(true)
            .focus_selected(self.picked)
            .position_in_set(self.index.saturating_add(1), self.count)
            .grid_cell(self.index)
            .shrink()
            .h_full()
            .pad_x(PADDING_X)
            .center()
            .rounded(Rounding::Control)
            .cursor(Cursor::Pointer)
            .focus_ring(2.0, -2.0, self.colors.mauve)
            .child(
                text(self.label.to_owned())
                    .font(TEXT_CAPTION)
                    .color(self.ink())
                    .truncate()
                    .help_when_truncated(self.label.to_owned())
                    .a11y_hidden(),
            )
    }

    fn hover(&self, element: El) -> El {
        let hover = blend(self.colors.mantle, self.colors.surface0, 0.5);
        let watched = pointer::land_press(
            pointer::watch::<S>(element).press_fill(pointer::press_fill(
                hover,
                blend(self.colors.mantle, self.colors.surface1, 0.5),
            )),
        );
        if pointer::hovers() {
            watched.hover_fill(hover)
        } else {
            watched
        }
    }

    fn bind(self, segment: El) -> El {
        match self.pick {
            Some(callback) => {
                segment.on_press_tx(pick_handler(callback, self.index))
            }
            None => segment,
        }
    }
}

fn pick_handler<S: 'static>(
    callback: Arc<Pick<S>>,
    index: usize,
) -> impl Fn(&mut S, &mut Tx) + 'static {
    move |state, tx| callback(state, index, tx)
}
