//! Answers card: how the window's reviews were graded, overall and by the state
//! the card was in.

use crate::components::Tip;
use rune::{El, col, el, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Bordered, Rounding},
};

use super::aggregate::{STATE_NAMES, Slice, Trend, state_help};
use super::chart::part;
use super::{State, card, days_copy, grouped, label};
use crate::theme::Pad;
use crate::theme::Space;

/// Rating labels in log order: `Again`, `Hard`, `Good`, `Easy`.
const RATINGS: [&str; 4] = ["Again", "Hard", "Good", "Easy"];
/// What each rating asks the scheduler for, for the legend's tooltips.
const RATING_HELP: [&str; 4] = [
    "Forgot the card. It comes back in its relearning step.",
    "Recalled it with effort. The next interval grows a little.",
    "Recalled it. The next interval grows as scheduled.",
    "Recalled it easily. The next interval grows the most.",
];
const ANSWER_BAR_HEIGHT: f32 = 22.0;
const STATE_BAR_HEIGHT: f32 = 12.0;
/// Room the count beside a state row keeps, enough for one up to the millions,
/// so every row's bar ends on the same edge.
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
            .filter_map(|(index, name)| {
                let answers = slice
                    .states
                    .get(index)
                    .filter(|answers| answers.answers() > 0)?;
                Some(state_row(state, index, name, &answers.ratings))
            })
            .fold(
                col()
                    .w_full()
                    .gap_by(Space::RELATED)
                    .child(mix_bar(
                        state,
                        "stats-answers",
                        &slice.ratings,
                        total,
                        ANSWER_BAR_HEIGHT,
                    ))
                    .child(legend(state, &percents, total)),
                El::child,
            );
        card(
            colors,
            "stats-card-answers",
            "Answers",
            Some(format!(
                "{}, {} answers, {} correct",
                days_copy(trend.days),
                grouped(total),
                correct(&percents, total),
            )),
            None,
        )
        .child(body)
    }
}

/// A stacked bar of the four ratings, sharing `total` answers.
#[expect(
    clippy::too_many_arguments,
    reason = "a mix bar is its key, counts, total, and height"
)]
fn mix_bar(
    state: &AppState,
    key: &str,
    ratings: &[usize; 4],
    total: usize,
    height: f32,
) -> El {
    let colors = state.colors();
    let percents = shares(ratings, total);
    let mut bar = row().key(key).w_full().h(height).clipped(Rounding::Pill);
    if total == 0 {
        return bar.fill(colors.surface0);
    }
    for (index, count) in ratings.iter().copied().enumerate() {
        if count == 0 {
            continue;
        }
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
                )),
        );
    }
    bar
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

/// One card state's own mix, named and counted beside its bar.
#[expect(
    clippy::too_many_arguments,
    reason = "a state row needs its state, name, counts, and ink"
)]
fn state_row(
    state: &AppState,
    index: usize,
    name: &str,
    ratings: &[usize; 4],
) -> El {
    let colors = state.colors();
    let total = ratings.iter().copied().fold(0_usize, usize::saturating_add);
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
        .child(row().grow(1.0).min_w(0.0).child(mix_bar(
            state,
            &format!("stats-answers-state-{index}-bar"),
            ratings,
            total,
            STATE_BAR_HEIGHT,
        )))
        .child(
            row().min_w(COUNT_COLUMN).justify_end().child(
                text(grouped(total))
                    .font(theme::text_style(12.0, 400.0))
                    .color(colors.overlay)
                    .nowrap(),
            ),
        )
}

/// The four ratings as whole percents, adding up to 100.
///
/// Rounding each share down on its own leaves the legend a point or two short,
/// so the leftover points go to the largest remainders.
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

/// The share that was not `Again`, as the card header reads it.
fn correct(percents: &[usize; 4], total: usize) -> String {
    if total == 0 {
        return String::from("\u{2013}");
    }
    let again = percents.first().copied().unwrap_or_default();
    let percent = 100_usize.saturating_sub(again);
    format!("{percent}%")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{correct, shares};

    #[test]
    fn percents_add_up() {
        let percents = shares(&[279, 361, 2_059, 369], 3_068);
        assert_eq!(percents, [9, 12, 67, 12]);
        assert_eq!(
            percents
                .iter()
                .copied()
                .fold(0_usize, usize::saturating_add),
            100,
            "a legend has to add up"
        );
    }

    // 9313397a: rounding each share down left the legend at 98 or 99, so
    // the leftover points go to the largest remainders and the whole
    // always adds up to 100.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn shares_add_up_and_stay_within_one_point(
            counts in (0u32..1_000_000, 0u32..1_000_000, 0u32..1_000_000, 0u32..1_000_000)
        ) {
            let ratings = [
                usize::try_from(counts.0).unwrap_or_default(),
                usize::try_from(counts.1).unwrap_or_default(),
                usize::try_from(counts.2).unwrap_or_default(),
                usize::try_from(counts.3).unwrap_or_default(),
            ];
            let total = ratings.iter().copied().fold(0_usize, usize::saturating_add);
            let percents = shares(&ratings, total);
            if total == 0 {
                prop_assert_eq!(percents, [0; 4]);
                prop_assert_eq!(correct(&percents, total), "\u{2013}");
            } else {
                prop_assert_eq!(
                    percents.iter().copied().fold(0_usize, usize::saturating_add),
                    100
                );
                // The leftover points belong to the largest remainders,
                // ties to the lower index, so the expected shares are exact.
                let mut want = [0_usize; 4];
                let mut remainders = [0_usize; 4];
                let mut assigned = 0_usize;
                for index in 0..4 {
                    let scaled = ratings[index].saturating_mul(100);
                    want[index] = scaled.div_euclid(total);
                    remainders[index] = scaled.rem_euclid(total);
                    assigned = assigned.saturating_add(want[index]);
                }
                let mut order = [0_usize, 1, 2, 3];
                order.sort_unstable_by(|left, right| {
                    remainders[*right]
                        .cmp(&remainders[*left])
                        .then_with(|| left.cmp(right))
                });
                for index in order.iter().take(100_usize.saturating_sub(assigned)) {
                    want[*index] = want[*index].saturating_add(1);
                }
                prop_assert_eq!(percents, want);
                prop_assert_eq!(
                    correct(&percents, total),
                    format!("{}%", 100_usize.saturating_sub(percents[0]))
                );
            }
        }
    }
}
