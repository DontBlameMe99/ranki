use crate::components::Tip;
use rune::{Color, El, Tx, col, el, row, text};

use crate::app::State as AppState;
use crate::theme::{self, Bordered, Palette, Rounding};
use crate::theme::{Pad, Space};

pub(super) const PLOT_HEIGHT: f32 = 176.0;
pub(super) const PEAK_HEIGHT: f32 = 150.0;
pub(super) const MIN_BAR: f32 = 5.0;
pub(super) const LABEL_ROOM: f32 = 30.0;
pub(super) const BAR_MAX: f32 = 72.0;
const AXIS_HEIGHT: f32 = 16.0;

pub(super) const fn gap_for(bars: usize) -> Space {
    if bars > 14 {
        Space::INLINE
    } else {
        Space::RELATED
    }
}

pub(super) fn geometry(inner: f32, bars: usize) -> (Space, f32) {
    let gap = gap_for(bars);
    let count = u16::try_from(bars).unwrap_or(u16::MAX);
    let used = f32::from(count.saturating_sub(1)) * gap.px();
    let bar = (inner.max(0.0) - used) / f32::from(count.max(1));
    (gap, bar.max(0.0))
}

pub(super) const fn bar_hue(
    count: usize,
    empty: Color,
    filled: Color,
) -> Color {
    if count == 0 { empty } else { filled }
}

pub(super) fn bar_height(value: usize, peak: usize) -> f32 {
    if value == 0 || peak == 0 {
        return MIN_BAR;
    }
    (PEAK_HEIGHT * part(value, peak) / 1_000.0)
        .round()
        .max(MIN_BAR)
}

pub(super) fn part(count: usize, total: usize) -> f32 {
    let scaled = u64::try_from(count).unwrap_or(0).saturating_mul(1_000);
    let share = scaled
        .checked_div(u64::try_from(total).unwrap_or(0))
        .unwrap_or_default();
    f32::from(u16::try_from(share).unwrap_or(u16::MAX))
}

pub(super) fn plot(key: &'static str, gap: Space, height: f32) -> El {
    row()
        .key(key)
        .w_full()
        .h(height)
        .gap_by(gap)
        .items_end()
        .min_w(0.0)
        .instant_changes()
}

pub(super) struct Bar {
    pub(super) key: String,
    pub(super) value: usize,
    pub(super) peak: usize,
    pub(super) hue: Color,
    pub(super) label: String,
    pub(super) selected: bool,
    pub(super) ink: Color,
}

impl Bar {
    pub(super) fn build(self) -> El {
        let Self {
            key,
            value,
            peak,
            hue,
            label,
            selected,
            ink,
        } = self;
        let press_key = key.clone();
        let mut filled = el()
            .key(key)
            .w_full()
            .max_w(BAR_MAX)
            .h(bar_height(value, peak))
            .rounded(Rounding::Mark)
            .fill(hue)
            .label(label.clone());
        if selected {
            filled = filled.outline(2.0, -2.0, ink);
        }
        bar_column(press_key, label).child(filled)
    }
}

fn bar_column(key: String, label: String) -> El {
    row()
        .key(format!("column-{key}"))
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .items_end()
        .justify_center()
        .tip(label)
        .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
            state.statistics.selected_bar =
                (state.statistics.selected_bar.as_deref()
                    != Some(key.as_str()))
                .then(|| key.clone());
        })
}
pub(super) struct SplitBar {
    pub(super) key: String,
    pub(super) due: usize,
    pub(super) done: usize,
    pub(super) peak: usize,
    pub(super) hue: Color,
    pub(super) done_hue: Color,
    pub(super) label: String,
    pub(super) selected: bool,
    pub(super) ink: Color,
}

impl SplitBar {
    pub(super) fn build(self) -> El {
        let Self {
            key,
            due,
            done,
            peak,
            hue,
            done_hue,
            label,
            selected,
            ink,
        } = self;
        let total = due.saturating_add(done);
        let height = bar_height(total, peak);
        let done_height = height * part(done, total) / 1_000.0;
        let press_key = key.clone();
        let mut filled = col()
            .key(key)
            .w_full()
            .max_w(BAR_MAX)
            .h(height)
            .rounded(Rounding::Mark)
            .clipped(Rounding::Mark)
            .child(el().w_full().h(height - done_height).fill(hue))
            .child(el().w_full().h(done_height).fill(done_hue))
            .label(label.clone());
        if selected {
            filled = filled.outline(2.0, -2.0, ink);
        }
        bar_column(press_key, label).child(filled)
    }
}

pub(super) fn axis_row(key: &'static str, gap: Space) -> El {
    row().key(key).w_full().h(AXIS_HEIGHT).gap_by(gap)
}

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

pub(super) struct AxisEnds {
    pub(super) key: &'static str,
    pub(super) first: String,
    pub(super) last: String,
    pub(super) first_help: &'static str,
    pub(super) last_help: &'static str,
    pub(super) colors: Palette,
}

impl AxisEnds {
    pub(super) fn build(self) -> El {
        let Self {
            key,
            first,
            last,
            first_help,
            last_help,
            colors,
        } = self;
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
}
