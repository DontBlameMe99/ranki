//! Shared bar-chart pieces for the statistics cards.

use crate::components::Tip;
use rune::{Color, El, el, row, text};

use crate::theme::{self, Bordered, Palette, Rounding};
use crate::theme::{Pad, Space};

/// Height of a plot and of its tallest bar.
pub(super) const PLOT_HEIGHT: f32 = 176.0;
pub(super) const PEAK_HEIGHT: f32 = 150.0;
/// Stub height for a bar without a count, so the baseline stays visible.
pub(super) const MIN_BAR: f32 = 5.0;
/// Bar width below which per-bar axis labels are dropped.
pub(super) const LABEL_ROOM: f32 = 30.0;
/// Widest a bar gets, so few-bucket charts keep their bar shape.
pub(super) const BAR_MAX: f32 = 72.0;
const AXIS_HEIGHT: f32 = 16.0;

/// Gap between bars: wider when the plot holds few of them.
pub(super) const fn gap_for(bars: usize) -> Space {
    if bars > 14 {
        Space::INLINE
    } else {
        Space::RELATED
    }
}

/// Gap and bar width for a plot `inner` wide holding `bars` bars.
pub(super) fn geometry(inner: f32, bars: usize) -> (Space, f32) {
    let gap = gap_for(bars);
    let count = u16::try_from(bars).unwrap_or(u16::MAX);
    let used = f32::from(count.saturating_sub(1)) * gap.px();
    let bar = (inner.max(0.0) - used) / f32::from(count.max(1));
    (gap, bar.max(0.0))
}

/// A bar's colour: muted when it counts nothing.
pub(super) const fn bar_hue(
    count: usize,
    empty: Color,
    filled: Color,
) -> Color {
    if count == 0 { empty } else { filled }
}

/// A bar's height for `value` against the plot's `peak`.
pub(super) fn bar_height(value: usize, peak: usize) -> f32 {
    if value == 0 || peak == 0 {
        return MIN_BAR;
    }
    (PEAK_HEIGHT * part(value, peak) / 1_000.0)
        .round()
        .max(MIN_BAR)
}

/// `count` as a share of `total`, in tenths of a percent.
///
/// Flex weights and bar heights need the ratio, not the count, so a year of
/// answers keeps its proportions instead of clamping at `u16::MAX`.
pub(super) fn part(count: usize, total: usize) -> f32 {
    let scaled = u64::try_from(count).unwrap_or(0).saturating_mul(1_000);
    let share = scaled
        .checked_div(u64::try_from(total).unwrap_or(0))
        .unwrap_or_default();
    f32::from(u16::try_from(share).unwrap_or(u16::MAX))
}

/// An empty plot: its bars grow from the bottom edge.
pub(super) fn plot(key: &'static str, gap: Space, height: f32) -> El {
    row()
        .key(key)
        .w_full()
        .h(height)
        .gap_by(gap)
        .items_end()
        .min_w(0.0)
        // Another range brings another set of bars. Landing them in one frame
        // keeps the bars of the range being left from drawing over the new
        // ones while they fade.
        .instant_changes()
}

/// One bar of a plot, grown to share the plot's width.
#[expect(
    clippy::too_many_arguments,
    reason = "a bar carries its key, value, ceiling, hue, and caption"
)]
pub(super) fn bar(
    key: String,
    value: usize,
    peak: usize,
    hue: Color,
    label: String,
) -> El {
    row()
        // A plot can swap one range's bars for another's, so each column keeps
        // its own identity under the bar it holds. The prefix keeps the bar's
        // own key the one a range counts.
        .key(format!("column-{key}"))
        .grow(1.0)
        .min_w(0.0)
        .items_end()
        .justify_center()
        // The whole column takes the pointer, so a bar reads out from its
        // top edge as well as from the few pixels it fills.
        .tip(label.clone())
        .child(
            el().key(key)
                .w_full()
                .max_w(BAR_MAX)
                .h(bar_height(value, peak))
                .rounded(Rounding::Mark)
                .fill(hue)
                .label(label),
        )
}

/// The row an axis sits in, above the dates of a plot.
pub(super) fn axis_row(key: &'static str, gap: Space) -> El {
    row().key(key).w_full().h(AXIS_HEIGHT).gap_by(gap)
}

/// One date under one bar.
pub(super) fn axis_cell(
    label: String,
    help: &'static str,
    colors: Palette,
) -> El {
    row().grow(1.0).min_w(0.0).justify_center().tip(help).child(
        text(label)
            .font(theme::text_style(11.0, 400.0))
            .color(colors.subtext)
            .max_lines(1),
    )
}

/// Dates at the two ends of a plot, for bars that cannot carry their own.
#[expect(
    clippy::too_many_arguments,
    reason = "an end axis is its key, both captions, their help, and ink"
)]
pub(super) fn axis_ends(
    key: &'static str,
    first: String,
    last: String,
    first_help: &'static str,
    last_help: &'static str,
    colors: Palette,
) -> El {
    row()
        .key(key)
        .w_full()
        .h(AXIS_HEIGHT)
        .justify_between()
        .child(
            text(first)
                .font(theme::text_style(11.0, 400.0))
                .color(colors.subtext)
                .help(first_help),
        )
        .child(
            text(last)
                .font(theme::text_style(11.0, 400.0))
                .color(colors.subtext)
                .help(last_help),
        )
}

#[cfg(test)]
mod tests {
    use super::{MIN_BAR, PEAK_HEIGHT, bar_height, geometry, part};
    use crate::theme::Space;

    #[test]
    fn bar_heights_keep_a_stub_for_empty_bars() {
        assert_eq!(bar_height(0, 120), MIN_BAR);
        assert_eq!(bar_height(120, 120), PEAK_HEIGHT);
        assert_eq!(bar_height(60, 120), 75.0);
        assert_eq!(bar_height(5, 0), MIN_BAR);
    }

    #[test]
    fn big_counts_keep_their_ratio() {
        assert_eq!(bar_height(80_000, 100_000), 120.0);
        assert_eq!(part(79_000, 120_000), 658.0);
        assert_eq!(part(5, 0), 0.0, "an empty plot has no share");
    }

    #[test]
    fn geometry_leaves_room_between_bars() {
        let (gap, bar) = geometry(926.0, 30);
        assert_eq!(gap, Space::INLINE);
        assert!((bar - 27.0).abs() < 0.2, "bar width {bar}");
        let (gap, bar) = geometry(926.0, 12);
        assert_eq!(gap, Space::RELATED);
        assert!((bar - 66.2).abs() < 0.2, "bar width {bar}");
    }
}
