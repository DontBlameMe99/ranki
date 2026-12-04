//! The deck options estimate: reviews expected on each of the next days.

use crate::components::Tip;
use rune::{El, col, el, row, text};

use crate::theme::{self, Bordered, Palette, Rounding};

use super::State;
use crate::theme::Pad;
use crate::theme::Space;

/// Days the estimate looks ahead.
pub(super) const DAYS: usize = 30;
const CHART_HEIGHT: f32 = 72.0;
const BAR_MIN_HEIGHT: f32 = 2.0;

pub(super) fn estimate(ui: &State, colors: Palette, width: f32) -> El {
    let counts = ui.estimate(DAYS);
    let total: usize = counts.iter().sum();
    let caption =
        format!("Next {DAYS} days at {:.2} retention", ui.retention());
    let chart = col().w_full().min_w(0.0).gap_by(Space::GROUP).child(
        row()
            .w_full()
            .min_w(0.0)
            .gap_by(Space::GROUP)
            .items_center()
            .child(
                text(caption)
                    .font(theme::text_style(12.0, 500.0))
                    .color(colors.subtext)
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .help(format!(
                        "The reviews FSRS expects this deck to hand you over the next {DAYS} days at this retention."
                    )),
            )
            .child(
                text(total_label(total))
                    .font(theme::text_style(12.0, 700.0))
                    .color(if total == 0 {
                        colors.overlay
                    } else {
                        colors.mauve
                    }),
            ),
    );
    if total == 0 {
        return chart.child(
            text("No reviews scheduled in this window.")
                .font(theme::text_style(12.0, 400.0))
                .color(colors.overlay),
        );
    }
    let peak = counts.iter().copied().max().unwrap_or_default();
    let gap = if width < 420.0 {
        Space::INLINE
    } else {
        Space::GROUP
    };
    let mut bars = row()
        .key("deck-options-estimate-bars")
        .w_full()
        .min_w(0.0)
        .h(CHART_HEIGHT)
        .gap_by(gap)
        .items_end();
    for (index, count) in counts.iter().enumerate() {
        bars = bars.child(bar(colors, index, *count, peak));
    }
    chart.child(bars).child(
        row()
            .w_full()
            .min_w(0.0)
            .justify_between()
            .child(axis_label(String::from("Today"), colors))
            .child(axis_label(format!("{DAYS} days"), colors)),
    )
}

fn total_label(total: usize) -> String {
    if total == 1 {
        return String::from("1 review");
    }
    format!("{total} reviews")
}

fn axis_label(label: String, colors: Palette) -> El {
    text(label)
        .font(theme::text_style(11.0, 400.0))
        .color(colors.overlay)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one bar needs its day, count, peak and palette"
)]
fn bar(colors: Palette, index: usize, count: usize, peak: usize) -> El {
    col()
        .key(format!("deck-options-estimate-bar-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h(CHART_HEIGHT)
        .justify_end()
        .rounded(Rounding::Mark)
        .fill(colors.surface0)
        .tip(bar_help(index, count))
        .child(
            el().w_full()
                .h(height(count, peak))
                .rounded(Rounding::Mark)
                .fill(hue(count, colors)),
        )
}

/// What one day's bar counts: the reviews FSRS expects to hand over that day.
fn bar_help(index: usize, count: usize) -> String {
    let day = match index {
        0 => String::from("Today"),
        1 => String::from("In 1 day"),
        _ => format!("In {index} days"),
    };
    match count {
        0 => format!("{day}: nothing predicted."),
        1 => format!("{day}: 1 review predicted."),
        _ => format!("{day}: {count} reviews predicted."),
    }
}

fn height(count: usize, peak: usize) -> f32 {
    if peak == 0 || count == 0 {
        return BAR_MIN_HEIGHT;
    }
    let filled = u16::try_from(count).unwrap_or(u16::MAX);
    let top = u16::try_from(peak).unwrap_or(u16::MAX);
    (CHART_HEIGHT * f32::from(filled) / f32::from(top))
        .round()
        .max(BAR_MIN_HEIGHT)
}

const fn hue(count: usize, colors: Palette) -> rune::Color {
    if count == 0 {
        colors.surface1
    } else {
        colors.mauve
    }
}
