//! Session clock, progress fraction, elapsed time, and summary copy.

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use ranki_model::{Card, CardType, DeckStats, Rating};

use crate::app::{State as AppState, View};

pub(super) fn now_secs() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    i64::try_from(secs).unwrap_or(0)
}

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

fn session_progress(completed: usize, total: usize) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let done = f32::from(u16::try_from(completed).unwrap_or(u16::MAX));
    let whole = f32::from(u16::try_from(total).unwrap_or(u16::MAX));
    (done / whole).clamp(0.0, 1.0)
}

pub(super) fn progress_fraction(state: &AppState) -> f32 {
    session_progress(state.review.completed, state.review.session_total)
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

pub(super) fn summary_title(answered: usize) -> String {
    match answered {
        0 => String::from("Nothing due"),
        1 => String::from("One card reviewed"),
        _ => format!("{answered} cards reviewed"),
    }
}

pub(super) fn skipped_copy(load_errors: usize) -> String {
    if load_errors == 1 {
        String::from("1 card was skipped.")
    } else {
        format!("{load_errors} cards were skipped.")
    }
}
