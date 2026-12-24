use std::collections::VecDeque;

use ranki_model::{Card, CardType, DeckStats, DeckSteps, Rating};

use crate::app::{State as AppState, View};
use ranki_model::num::{
    f32_from_usize, u32_from_f64_saturating, u64_from_f64_saturating,
};

pub(super) fn whole_seconds(seconds: f64) -> u64 {
    if seconds <= 0.0 {
        0
    } else {
        u64_from_f64_saturating(seconds.floor())
    }
}

pub(super) fn answer_millis(elapsed: f64) -> u32 {
    let millis = (elapsed.max(0.0) * 1000.0).round();
    u32_from_f64_saturating(millis)
}

pub(super) fn duration_label(seconds: f64) -> String {
    let total = whole_seconds(seconds);
    if total < 60 {
        return format!("{total}s");
    }
    if total < 3_600 {
        let minutes = total.div_euclid(60);
        let remainder = total.rem_euclid(60);
        return format!("{minutes}m {remainder}s");
    }
    let hours = total.div_euclid(3_600);
    let minutes = total.rem_euclid(3_600).div_euclid(60);
    format!("{hours}h {minutes}m")
}

fn session_progress(done: usize, total: usize) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let ratio = f32_from_usize(done.min(total)) / f32_from_usize(total);
    ratio.clamp(0.0, 1.0)
}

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

fn stored_steps(card: &Card) -> usize {
    usize::try_from(card.left.rem_euclid(1_000)).unwrap_or(0)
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
    state.ui_review_progress_session_elapsed()
}

pub(super) fn session_complete(state: &AppState) -> bool {
    state.ui_review_progress_session_complete()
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

impl AppState {
    pub(super) fn ui_review_progress_session_complete(&self) -> bool {
        self.view == View::Review
            && self.review.current.is_none()
            && self.review.answered > 0
    }

    pub(super) fn ui_review_progress_session_elapsed(&self) -> f64 {
        let live = if self.review.current.is_some() {
            self.review.focused_elapsed
        } else {
            0.0
        };
        self.review.studied + live
    }
}
