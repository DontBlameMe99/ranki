//! Intervals card: how long the reviews you were given actually last.

use rune::{El, col};

use crate::{app::State as AppState, theme::Palette};

use super::aggregate::{INTERVAL_LABELS, Slice};
use super::chart::{
    LABEL_ROOM, PLOT_HEIGHT, axis_cell, axis_ends, axis_row, bar, bar_hue,
    geometry, peak_label, plot,
};
use super::{CARD_PADDING_X, State, card, grouped};

impl State {
    pub(super) fn intervals(state: &AppState, slice: &Slice, width: f32) -> El {
        let colors = state.colors();
        let (gap, bar_width) =
            geometry(width - 2.0 * CARD_PADDING_X, INTERVAL_LABELS.len());
        let peak = slice.intervals.iter().copied().max().unwrap_or_default();
        let mut bars = plot("stats-interval-bars", gap, PLOT_HEIGHT);
        for (index, name) in INTERVAL_LABELS.iter().copied().enumerate() {
            let count = slice.intervals.get(index).copied().unwrap_or(0);
            bars = bars.child(bar(
                format!("stats-interval-bar-{index}"),
                count,
                peak,
                bar_hue(count, colors.surface0, colors.mauve),
                format!("{name}, {} reviews", grouped(count)),
            ));
        }
        let axis = interval_axis(colors, gap, bar_width >= LABEL_ROOM);
        let total = slice
            .intervals
            .iter()
            .copied()
            .fold(0_usize, usize::saturating_add);
        card(
            colors,
            "stats-card-intervals",
            "Intervals",
            Some(summary(slice, total)),
            None,
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(peak_label(
                    format!("max {} reviews", grouped(peak)),
                    colors,
                ))
                .child(bars)
                .child(axis),
        )
    }
}

/// The bucket names under the histogram, or its two ends when they would not fit.
fn interval_axis(colors: Palette, gap: f32, labelled: bool) -> El {
    if !labelled {
        return axis_ends(
            "stats-interval-axis",
            String::from(INTERVAL_LABELS.first().copied().unwrap_or_default()),
            String::from(INTERVAL_LABELS.last().copied().unwrap_or_default()),
            colors,
        );
    }
    INTERVAL_LABELS
        .into_iter()
        .fold(axis_row("stats-interval-axis", gap), |cells, name| {
            cells.child(axis_cell(String::from(name), colors))
        })
}

/// What the card says above its empty or filled histogram.
fn summary(slice: &Slice, total: usize) -> String {
    let counted = format!("{} reviews", grouped(total));
    match span_name(slice) {
        Some(span) => format!("{counted}, most cards last {span}"),
        None => counted,
    }
}

/// The interval bucket most review cards landed in.
fn span_name(slice: &Slice) -> Option<String> {
    let mut best = (0_usize, 0_usize);
    for (index, count) in slice.intervals.iter().copied().enumerate() {
        if count > best.1 {
            best = (index, count);
        }
    }
    if best.1 == 0 {
        return None;
    }
    INTERVAL_LABELS.get(best.0).map(|name| String::from(*name))
}
