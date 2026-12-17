use crate::components::Tip;
use rune::{El, col, el, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Bordered, Rounding},
};

use super::aggregate::{STATE_NAMES, Slice, Trend, state_help};
use super::chart::part;
use super::{StatCard, State, card, grouped, label};
use crate::theme::Pad;
use crate::theme::Space;

const RATINGS: [&str; 4] = ["Again", "Hard", "Good", "Easy"];
const RATING_HELP: [&str; 4] = [
    "Forgot the card. It comes back in its relearning step.",
    "Recalled it with effort. The next interval grows a little.",
    "Recalled it. The next interval grows as scheduled.",
    "Recalled it easily. The next interval grows the most.",
];
const ANSWER_BAR_HEIGHT: f32 = 22.0;
const STATE_BAR_HEIGHT: f32 = 12.0;
const COUNT_COLUMN: f32 = 56.0;

impl State {
    pub(super) fn answers(
        state: &AppState,
        trend: &Trend,
        slice: &Slice,
    ) -> El {
        let colors = state.colors();
        let total = slice.answers();
        let percents = shares(&slice.ratings, total);
        let body = STATE_NAMES
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(index, _)| {
                let answers = slice
                    .states
                    .get(index)
                    .filter(|answers| answers.answers() > 0)?;
                Some(AnswersUi { state }.state_row(index, &answers.ratings))
            })
            .fold(
                col()
                    .w_full()
                    .gap_by(Space::RELATED)
                    .child(
                        AnswersUi { state }
                            .mix_bar(MixBar::Overall, &slice.ratings),
                    )
                    .child(legend(state, &percents, total)),
                El::child,
            );
        card(
            colors,
            StatCard {
                key: "stats-card-answers",
                title: "Answers",
                subtitle: Some(format!(
                    "{}, {} answers, {} correct",
                    theme::counted(trend.days, "day"),
                    grouped(total),
                    correct(&percents, total),
                )),
                side: None,
            },
        )
        .child(body)
    }
}

fn legend(state: &AppState, percents: &[usize; 4], total: usize) -> El {
    let colors = state.colors();
    let mut items = row().w_full().gap_by(Space::units(5)).flex_wrap();
    for (index, name) in RATINGS.into_iter().enumerate() {
        let code = u8::try_from(index).unwrap_or(0).saturating_add(1);
        let help = RATING_HELP.get(index).copied().unwrap_or_default();
        let percent = percents.get(index).copied().unwrap_or_default();
        let share = if total == 0 {
            String::from("\u{2013}")
        } else {
            format!("{percent}%")
        };
        items = items.child(
            row()
                .key(format!("stats-answers-legend-{index}"))
                .items_center()
                .gap_by(Space::GROUP)
                .tip(help)
                .child(
                    el().w(8.0)
                        .h(8.0)
                        .rounded(Rounding::Pill)
                        .fill(theme::rating_fill(code, state.theme())),
                )
                .child(label(name, 13.0, colors.subtext))
                .child(
                    text(share)
                        .font(theme::text_style(13.0, 600.0))
                        .color(theme::rating_label(code, state.theme())),
                ),
        );
    }
    items
}

fn shares(ratings: &[usize; 4], total: usize) -> [usize; 4] {
    let mut percents = [0_usize; 4];
    if total == 0 {
        return percents;
    }
    let mut remainders = [0_usize; 4];
    let mut assigned = 0_usize;
    for ((percent, remainder), count) in percents
        .iter_mut()
        .zip(remainders.iter_mut())
        .zip(ratings.iter().copied())
    {
        let scaled = count.saturating_mul(100);
        let whole = scaled.checked_div(total).unwrap_or_default();
        *percent = whole;
        *remainder = scaled.checked_rem(total).unwrap_or_default();
        assigned = assigned.saturating_add(whole);
    }
    let mut order = [0_usize, 1, 2, 3];
    order.sort_unstable_by(|left, right| {
        let by_remainder = remainders
            .get(*right)
            .unwrap_or(&0)
            .cmp(remainders.get(*left).unwrap_or(&0));
        by_remainder.then(left.cmp(right))
    });
    for index in order.into_iter().take(100_usize.saturating_sub(assigned)) {
        if let Some(percent) = percents.get_mut(index) {
            *percent = percent.saturating_add(1);
        }
    }
    percents
}

fn correct(percents: &[usize; 4], total: usize) -> String {
    if total == 0 {
        return String::from("\u{2013}");
    }
    let again = percents.first().copied().unwrap_or_default();
    let percent = 100_usize.saturating_sub(again);
    format!("{percent}%")
}

struct AnswersUi<'a> {
    state: &'a AppState,
}

#[derive(Clone, Copy)]
enum MixBar {
    Overall,
    State(usize),
}

impl MixBar {
    fn key(self) -> String {
        match self {
            Self::Overall => String::from("stats-answers"),
            Self::State(index) => {
                format!("stats-answers-state-{index}-bar")
            }
        }
    }

    const fn height(self) -> f32 {
        match self {
            Self::Overall => ANSWER_BAR_HEIGHT,
            Self::State(_) => STATE_BAR_HEIGHT,
        }
    }
}

impl AnswersUi<'_> {
    fn mix_bar(&self, bar_spec: MixBar, ratings: &[usize; 4]) -> El {
        let state = self.state;
        let key = bar_spec.key();
        let height = bar_spec.height();
        let total =
            ratings.iter().copied().fold(0_usize, usize::saturating_add);
        let colors = state.colors();
        let percents = shares(ratings, total);
        let mut bar = row()
            .key(key.clone())
            .w_full()
            .h(height)
            .clipped(Rounding::Pill);
        if total == 0 {
            return bar.fill(colors.surface0);
        }
        for (index, count) in ratings
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, count)| *count != 0)
        {
            let code = u8::try_from(index).unwrap_or(0).saturating_add(1);
            bar = bar.child(
                el().key(format!("{key}-segment-{index}"))
                    .grow(part(count, total))
                    .h(height)
                    .fill(theme::rating_fill(code, state.theme()))
                    .label(format!(
                        "{}, {}%, {} answers",
                        RATINGS.get(index).copied().unwrap_or("Rating"),
                        percents.get(index).copied().unwrap_or_default(),
                        grouped(count)
                    ))
                    .tip(format!(
                        "{}: {} answers, {}%.",
                        RATINGS.get(index).copied().unwrap_or("Rating"),
                        grouped(count),
                        percents.get(index).copied().unwrap_or_default()
                    )),
            );
        }
        bar
    }

    fn state_row(&self, index: usize, ratings: &[usize; 4]) -> El {
        let state = self.state;
        let name = STATE_NAMES.get(index).copied().unwrap_or_default();
        let colors = state.colors();
        let total =
            ratings.iter().copied().fold(0_usize, usize::saturating_add);
        row()
            .key(format!("stats-answers-state-{index}"))
            .w_full()
            .items_center()
            .gap_by(Space::RELATED)
            .tip(state_help(index))
            .child(
                row()
                    .w(58.0)
                    .child(label(name, 13.0, colors.subtext).max_lines(1)),
            )
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(self.mix_bar(MixBar::State(index), ratings)),
            )
            .child(
                row().min_w(COUNT_COLUMN).justify_end().child(
                    text(grouped(total))
                        .font(theme::text_style(12.0, 400.0))
                        .color(colors.overlay)
                        .nowrap(),
                ),
            )
    }
}
