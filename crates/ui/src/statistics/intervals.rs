use rune::{El, col};

use crate::{app::State as AppState, theme::Palette};

use super::aggregate::{INTERVAL_LABELS, INTERVALS, Slice};
use super::chart::{
    AxisEnds, Bar, LABEL_ROOM, PLOT_HEIGHT, axis_cell, axis_row, bar_hue,
    geometry, plot,
};
use super::{CARD_PADDING_X, StatCard, State, card, grouped};
use crate::theme::Pad;
use crate::theme::Space;

impl State {
    pub(super) fn intervals(state: &AppState, slice: &Slice, width: f32) -> El {
        let colors = state.colors();
        let (gap, bar_width) =
            geometry(width - 2.0 * CARD_PADDING_X.px(), INTERVAL_LABELS.len());
        let peak = slice.intervals.iter().copied().max().unwrap_or_default();
        let mut bars = plot("stats-interval-bars", gap, PLOT_HEIGHT);
        let mut shown: Option<String> = None;
        for (index, name) in INTERVAL_LABELS.iter().copied().enumerate() {
            let count = slice.intervals.get(index).copied().unwrap_or(0);
            let key = format!("stats-interval-bar-{index}");
            let label = format!("{name}, {} reviews", grouped(count));
            let picked =
                state.statistics.selected_bar.as_deref() == Some(key.as_str());
            shown = picked.then(|| label.clone()).or(shown);
            bars = bars.child(
                Bar {
                    key,
                    value: count,
                    peak,
                    hue: bar_hue(count, colors.surface0, colors.mauve),
                    label,
                    selected: picked,
                    ink: colors.text,
                }
                .build(),
            );
        }
        let axis = interval_axis(colors, gap, bar_width >= LABEL_ROOM);
        let total = slice
            .intervals
            .iter()
            .copied()
            .fold(0_usize, usize::saturating_add);
        card(
            colors,
            StatCard {
                key: "stats-card-intervals",
                title: "Intervals",
                subtitle: Some(shown.unwrap_or_else(|| summary(slice, total))),
                side: None,
            },
        )
        .child(col().w_full().gap_by(Space::GROUP).child(bars).child(axis))
    }
}

fn interval_axis(colors: Palette, gap: Space, labelled: bool) -> El {
    if !labelled {
        return AxisEnds {
            key: "stats-interval-axis",
            first: String::from(
                INTERVAL_LABELS.first().copied().unwrap_or_default(),
            ),
            last: String::from(
                INTERVAL_LABELS.last().copied().unwrap_or_default(),
            ),
            first_help: bucket_help(0),
            last_help: bucket_help(INTERVALS.saturating_sub(1)),
            colors,
        }
        .build();
    }
    INTERVAL_LABELS.into_iter().enumerate().fold(
        axis_row("stats-interval-axis", gap),
        |cells, (index, name)| {
            cells.child(axis_cell(
                String::from(name),
                bucket_help(index),
                colors,
            ))
        },
    )
}

const fn bucket_help(index: usize) -> &'static str {
    match index {
        0 => "Cards scheduled again in 1 day after this review.",
        1 => "Cards scheduled again in 2 to 7 days after this review.",
        2 => "Cards scheduled again in 8 to 30 days after this review.",
        3 => "Cards scheduled again in 1 to 6 months after this review.",
        4 => "Cards scheduled again in 6 to 12 months after this review.",
        _ => "Cards scheduled again in a year or more after this review.",
    }
}

fn summary(slice: &Slice, total: usize) -> String {
    let counted = format!("{} reviews", grouped(total));
    match span_name(slice) {
        Some(span) => format!("{counted}, most cards last {span}"),
        None => counted,
    }
}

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
