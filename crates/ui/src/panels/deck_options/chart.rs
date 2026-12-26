use crate::components::Tip;
use rune::{El, col, el, row, text};

use crate::theme::{self, Bordered, Palette, Rounding};

use super::State;
use crate::theme::Pad;
use crate::theme::Space;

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
                        "The cards due over the next {DAYS} days at this retention, including new cards at the daily limit."
                    )),
            )
            .child(
                text(theme::counted(total, "card"))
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
            text("No cards due in this window.")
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
    let chart_bars = ChartBars { colors, peak };
    for (index, count) in counts.iter().enumerate() {
        bars = bars.child(chart_bars.bar(index, *count));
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

fn axis_label(label: String, colors: Palette) -> El {
    text(label)
        .font(theme::text_style(11.0, 400.0))
        .color(colors.overlay)
}

#[derive(Clone, Copy)]
struct ChartBars {
    colors: Palette,
    peak: usize,
}

impl ChartBars {
    fn bar(&self, index: usize, count: usize) -> El {
        let colors = self.colors;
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
                    .h(theme::BarScale::new(CHART_HEIGHT, BAR_MIN_HEIGHT)
                        .height(count, self.peak))
                    .rounded(Rounding::Mark)
                    .fill(hue(count, colors)),
            )
    }
}

fn bar_help(index: usize, count: usize) -> String {
    let day = match index {
        0 => String::from("Today"),
        1 => String::from("In 1 day"),
        _ => format!("In {index} days"),
    };
    match count {
        0 => format!("{day}: 0 due predicted."),
        1 => format!("{day}: 1 card due predicted."),
        _ => format!("{day}: {count} cards due predicted."),
    }
}

const fn hue(count: usize, colors: Palette) -> rune::Color {
    if count == 0 {
        colors.surface1
    } else {
        colors.mauve
    }
}
