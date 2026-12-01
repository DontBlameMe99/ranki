//! Shared bar-chart pieces for the statistics cards.

use rune::{Color, El, col, el, row, text};

use crate::theme::{self, Palette};

/// Height of a plot and of its tallest bar.
pub(super) const PLOT_HEIGHT: f32 = 176.0;
pub(super) const PEAK_HEIGHT: f32 = 150.0;
/// Height of a plot whose bars carry a count above and a name below.
pub(super) const NAMED_PLOT_HEIGHT: f32 =
    PEAK_HEIGHT + 2.0 * (LABEL_LINE + BAR_GAP);
/// One line of a bar's caption, and the gap between it and the bar.
const LABEL_LINE: f32 = 16.0;
const BAR_GAP: f32 = 6.0;
/// Stub height for a bar without a count, so the baseline stays visible.
pub(super) const MIN_BAR: f32 = 5.0;
/// Bar width below which per-bar axis labels are dropped.
pub(super) const LABEL_ROOM: f32 = 30.0;
/// Widest a bar gets, so few-bucket charts keep their bar shape.
pub(super) const BAR_MAX: f32 = 72.0;
const AXIS_HEIGHT: f32 = 16.0;

/// Gap between bars: wider when the plot holds few of them.
pub(super) const fn gap_for(bars: usize) -> f32 {
    if bars > 14 { 4.0 } else { 10.0 }
}

/// Gap and bar width for a plot `inner` wide holding `bars` bars.
pub(super) fn geometry(inner: f32, bars: usize) -> (f32, f32) {
    let gap = gap_for(bars);
    let count = u16::try_from(bars).unwrap_or(u16::MAX);
    let used = f32::from(count.saturating_sub(1)) * gap;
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
pub(super) fn plot(key: &'static str, gap: f32, height: f32) -> El {
    row()
        .key(key)
        .w_full()
        .h(height)
        .gap(gap)
        .items_end()
        .min_w(0.0)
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
        .grow(1.0)
        .min_w(0.0)
        .items_end()
        .justify_center()
        .child(
            el().key(key)
                .w_full()
                .max_w(BAR_MAX)
                .h(bar_height(value, peak))
                .radius(6.0)
                .fill(hue)
                .label(label),
        )
}

/// One bar with its count above it and its name under it.
#[expect(
    clippy::too_many_arguments,
    reason = "a tall bar carries its key, values, hue, and both captions"
)]
pub(super) fn tall_bar(
    key: String,
    value: usize,
    peak: usize,
    hue: Color,
    count: &str,
    name: &str,
    colors: Palette,
) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_end()
        .gap(BAR_GAP)
        .child(
            text(count)
                .font(theme::text_style(13.0, 500.0))
                .color(colors.text),
        )
        .child(
            el().key(key)
                .w_full()
                .max_w(56.0)
                .h(bar_height(value, peak))
                .radius(8.0)
                .fill(hue),
        )
        .child(text(name).font(theme::text_style(13.0, 500.0)).color(
            if value == 0 {
                colors.overlay
            } else {
                colors.subtext
            },
        ))
}

/// The row an axis sits in, above the dates of a plot.
pub(super) fn axis_row(key: &'static str, gap: f32) -> El {
    row().key(key).w_full().h(AXIS_HEIGHT).gap(gap)
}

/// One date under one bar.
pub(super) fn axis_cell(label: String, colors: Palette) -> El {
    row().grow(1.0).min_w(0.0).justify_center().child(
        text(label)
            .font(theme::text_style(11.0, 400.0))
            .color(colors.subtext)
            .max_lines(1),
    )
}

/// Dates at the two ends of a plot, for bars that cannot carry their own.
#[expect(
    clippy::too_many_arguments,
    reason = "an end axis is its key, both captions, and ink"
)]
pub(super) fn axis_ends(
    key: &'static str,
    first: String,
    last: String,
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
                .color(colors.subtext),
        )
        .child(
            text(last)
                .font(theme::text_style(11.0, 400.0))
                .color(colors.subtext),
        )
}

/// The plot's ceiling, named in the corner above it.
pub(super) fn peak_label(value: impl Into<String>, colors: Palette) -> El {
    row().w_full().justify_end().child(
        text(value.into())
            .font(theme::text_style(11.0, 400.0))
            .color(colors.overlay),
    )
}

#[cfg(test)]
mod tests {
    use super::{MIN_BAR, PEAK_HEIGHT, bar_height, geometry, part};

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
        assert_eq!(gap, 4.0);
        assert!((bar - 27.0).abs() < 0.2, "bar width {bar}");
        let (gap, bar) = geometry(926.0, 12);
        assert_eq!(gap, 10.0);
        assert!((bar - 68.0).abs() < 0.2, "bar width {bar}");
    }
}
