//! Answers card: how the window's reviews were graded, overall and by the state
//! the card was in.

use rune::{El, col, el, row, text};

use crate::{
    app::State as AppState,
    theme::{self, Bordered, Rounding, SPACE_GROUP, SPACE_RELATED},
};

use super::aggregate::{STATE_NAMES, Slice, Trend, state_help};
use super::chart::part;
use super::{State, card, days_copy, grouped, label};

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

impl State {
    pub(super) fn answers(
        state: &AppState,
        trend: &Trend,
        slice: &Slice,
    ) -> El {
        let colors = state.colors();
        let total = slice.answers();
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
                    .gap(SPACE_RELATED)
                    .child(mix_bar(
                        state,
                        "stats-answers",
                        &slice.ratings,
                        total,
                        ANSWER_BAR_HEIGHT,
                    ))
                    .child(legend(state, &slice.ratings, total)),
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
                share(
                    total.saturating_sub(
                        slice.ratings.first().copied().unwrap_or_default()
                    ),
                    total
                ),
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
                    "{}, {}, {} answers",
                    RATINGS.get(index).copied().unwrap_or("Rating"),
                    share(count, total),
                    grouped(count)
                )),
        );
    }
    bar
}

fn legend(state: &AppState, ratings: &[usize; 4], total: usize) -> El {
    let colors = state.colors();
    let mut items = row().w_full().gap(20.0).flex_wrap();
    for (index, name) in RATINGS.into_iter().enumerate() {
        let code = u8::try_from(index).unwrap_or(0).saturating_add(1);
        let count = ratings.get(index).copied().unwrap_or(0);
        let help = RATING_HELP.get(index).copied().unwrap_or_default();
        items = items.child(
            row()
                .key(format!("stats-answers-legend-{index}"))
                .items_center()
                .gap(SPACE_GROUP)
                .help(help)
                .child(
                    el().w(8.0)
                        .h(8.0)
                        .rounded(Rounding::Pill)
                        .fill(theme::rating_fill(code, state.theme())),
                )
                .child(label(name, 13.0, colors.subtext))
                .child(
                    text(share(count, total))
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
        .gap(SPACE_RELATED)
        .help(state_help(index))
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
            text(grouped(total))
                .font(theme::text_style(12.0, 400.0))
                .color(colors.overlay),
        )
}

fn share(count: usize, total: usize) -> String {
    if total == 0 {
        return String::from("\u{2013}");
    }
    let percent = count.saturating_mul(100).div_euclid(total);
    format!("{percent}%")
}
