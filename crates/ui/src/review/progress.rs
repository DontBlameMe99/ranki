//! Session clock, progress fraction, elapsed time, and summary copy.

use std::collections::VecDeque;

use ranki_model::{Card, CardType, DeckStats, DeckSteps, Rating};

use crate::app::{State as AppState, View};

pub(super) use crate::app::now_secs;
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "session time is clamped to a non-negative whole second"
)]
pub(super) fn whole_seconds(seconds: f64) -> u64 {
    if seconds <= 0.0 {
        0
    } else {
        seconds.floor() as u64
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "answer time is capped at the deck's 60 second maximum"
)]
pub(super) fn answer_millis(elapsed: f64) -> u32 {
    let millis = (elapsed.max(0.0) * 1000.0).round();
    u32::try_from(millis as u64).unwrap_or(u32::MAX)
}

#[expect(
    clippy::integer_division,
    reason = "duration labels divide whole seconds"
)]
pub(super) fn duration_label(seconds: f64) -> String {
    let total = whole_seconds(seconds);
    if total < 60 {
        return format!("{total}s");
    }
    if total < 3_600 {
        return format!("{}m {}s", total / 60, total % 60);
    }
    format!("{}h {}m", total / 3_600, (total % 3_600) / 60)
}

fn session_progress(done: usize, total: usize) -> f32 {
    if total == 0 {
        return 0.0;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a session weight ratio stays exact enough in f64"
    )]
    let graded = done.min(total) as f64;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a session weight ratio stays exact enough in f64"
    )]
    let whole = total as f64;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the clamped ratio fits f32"
    )]
    let ratio = (graded / whole) as f32;
    ratio.clamp(0.0, 1.0)
}

/// The grades a card needs before it leaves today: one per learning step, so
/// a new card moves the bar further than a review card that takes one grade.
pub(super) fn card_weight(card: &Card, steps: &DeckSteps) -> usize {
    match card.card_type {
        CardType::New => steps.learning.len().max(1),
        CardType::Learning => {
            stored_steps(card).min(steps.learning.len()).max(1)
        }
        CardType::Relearning => {
            stored_steps(card).min(steps.relearning.len()).max(1)
        }
        CardType::Review => 1,
    }
}

/// Anki packs the steps still to go into the low digits of `left`.
fn stored_steps(card: &Card) -> usize {
    usize::try_from(card.left % 1_000).unwrap_or(0)
}

fn remaining_weight(state: &AppState) -> usize {
    let review = &state.review;
    review
        .current
        .iter()
        .chain(review.queue.iter())
        .chain(review.pending.iter())
        .filter_map(|card| review.weights.get(&card.id).copied())
        .fold(0, usize::saturating_add)
}

pub(super) fn progress_fraction(state: &AppState) -> f32 {
    let total = state.review.session_weight;
    session_progress(total.saturating_sub(remaining_weight(state)), total)
}

pub(super) fn queue_counts(
    current: Option<&Card>,
    queue: &VecDeque<Card>,
    pending: &VecDeque<Card>,
) -> DeckStats {
    let mut counts = DeckStats::default();
    for card in current
        .into_iter()
        .chain(queue.iter())
        .chain(pending.iter())
    {
        counts.total_cards = counts.total_cards.saturating_add(1);
        match card.card_type {
            CardType::New => {
                counts.new_cards = counts.new_cards.saturating_add(1);
            }
            CardType::Learning | CardType::Relearning => {
                counts.learning_cards = counts.learning_cards.saturating_add(1);
            }
            CardType::Review => {
                counts.review_cards = counts.review_cards.saturating_add(1);
            }
        }
    }
    counts
}

pub(super) fn session_elapsed(state: &AppState) -> f64 {
    let live = if state.review.current.is_some() {
        state.review.focused_elapsed
    } else {
        0.0
    };
    state.review.studied + live
}

pub(super) fn session_complete(state: &AppState) -> bool {
    state.view == View::Review
        && state.review.current.is_none()
        && state.review.answered > 0
}

pub(super) const fn rating_name(rating: Rating) -> &'static str {
    match rating {
        Rating::Again => "Again",
        Rating::Hard => "Hard",
        Rating::Good => "Good",
        Rating::Easy => "Easy",
    }
}

pub(super) fn skipped_copy(load_errors: usize) -> String {
    if load_errors == 1 {
        String::from("1 card was skipped.")
    } else {
        format!("{load_errors} cards were skipped.")
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::{Card, CardQueue, CardType, DeckSteps};

    use proptest::prelude::*;
    use proptest::sample::select;

    use super::card_weight;
    use super::session_progress;

    fn card(card_type: CardType, left: u32) -> Card {
        Card {
            id: 1,
            note_id: 1,
            deck_id: 1,
            ordinal: 0,
            modified: 0,
            usn: 0,
            card_type,
            queue: CardQueue::Learning,
            due: 0,
            interval: 0,
            factor: 0,
            reps: 0,
            lapses: 0,
            left,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
        }
    }

    fn steps(learning: usize, relearning: usize) -> DeckSteps {
        DeckSteps {
            learning: vec![60; learning],
            relearning: vec![600; relearning],
        }
    }

    #[test]
    fn a_card_weighs_the_grades_it_needs_to_leave_today() {
        let two = steps(2, 2);
        assert_eq!(card_weight(&card(CardType::New, 0), &two), 2, "two steps");
        assert_eq!(
            card_weight(&card(CardType::New, 0), &steps(0, 2)),
            1,
            "no steps"
        );
        assert_eq!(
            card_weight(&card(CardType::Learning, 2), &two),
            2,
            "two steps left"
        );
        assert_eq!(
            card_weight(&card(CardType::Learning, 0), &two),
            1,
            "a finished step still needs one grade"
        );
        assert_eq!(
            card_weight(&card(CardType::Learning, 5), &two),
            2,
            "stored steps beyond the deck's count are capped"
        );
        assert_eq!(
            card_weight(&card(CardType::Relearning, 3), &steps(1, 3)),
            3,
            "relearning counts its own steps"
        );
        assert_eq!(
            card_weight(&card(CardType::Relearning, 3), &steps(1, 1)),
            1,
            "relearning is capped by its own count"
        );
        assert_eq!(
            card_weight(&card(CardType::Review, 0), &two),
            1,
            "one grade"
        );
    }

    // 7468f5ce: progress weighs the grades a card still needs, so a new
    // card moves the bar further than a review card that takes one grade.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn card_weight_counts_the_grades_still_needed(
            card_type in select(vec![
                CardType::New,
                CardType::Learning,
                CardType::Relearning,
                CardType::Review,
            ]),
            left in 0u32..10_000,
            learning in 0usize..6,
            relearning in 0usize..6,
        ) {
            let stored = usize::try_from(left.rem_euclid(1_000)).unwrap_or_default();
            let want = match card_type {
                CardType::New => learning.max(1),
                CardType::Learning => stored.min(learning).max(1),
                CardType::Relearning => stored.min(relearning).max(1),
                CardType::Review => 1,
            };
            prop_assert_eq!(card_weight(&card(card_type, left), &steps(learning, relearning)), want);
        }

        #[test]
        fn session_progress_stays_a_fraction_and_only_grows(
            first in 0u32..200_000,
            extra in 0u32..1_000,
            total_in in 0u32..200_000,
        ) {
            let total = usize::try_from(total_in).unwrap_or_default();
            let done = usize::try_from(first).unwrap_or_default();
            let later = done.saturating_add(usize::try_from(extra).unwrap_or_default());
            let early = session_progress(done, total);
            let late = session_progress(later, total);
            prop_assert!((0.0..=1.0).contains(&early), "{}", early);
            prop_assert!((0.0..=1.0).contains(&late), "{}", late);
            prop_assert!(late >= early - 0.000_1, "{} after {}", late, early);
            if total > 0 {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    reason = "generated weights stay exact in f64"
                )]
                let want = (done.min(total) as f64 / total as f64) as f32;
                prop_assert!((early - want).abs() <= 0.000_1, "{} vs {}", early, want);
            }
            if total == 0 {
                prop_assert!((early - 0.0).abs() <= 0.000_1, "{}", early);
            }
            if total > 0 && done >= total {
                prop_assert!((early - 1.0).abs() <= 0.000_1, "{}", early);
            }
        }
    }

    #[test]
    fn stored_steps_read_the_low_digits_of_left() {
        assert_eq!(
            card_weight(&card(CardType::Learning, 2002), &steps(6, 6)),
            2
        );
        assert_eq!(
            card_weight(&card(CardType::Learning, u32::MAX), &steps(6, 6)),
            6
        );
    }
}
