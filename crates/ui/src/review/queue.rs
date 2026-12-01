//! Session queue: pending learning steps and the next card to put on stage.

use std::collections::{HashMap, VecDeque};

use ranki_model::{Card, CardQueue, DeckSteps, Id};

use crate::{app::State as AppState, study_ahead};

use super::{
    LEARN_AHEAD_SECS,
    cards::{clear_stage, load_card},
    progress::{card_weight, now_secs, progress_fraction},
};

/// Splits the due cards into the queue and the pending learning steps.
pub(super) fn seed_session(state: &mut AppState, cards: Vec<Card>) {
    let mut per_deck: HashMap<Id, DeckSteps> = HashMap::new();
    for card in &cards {
        let steps = per_deck
            .entry(card.deck_id)
            .or_insert_with(|| deck_steps(state, card.deck_id));
        let weight = card_weight(card, steps);
        state.review.weights.insert(card.id, weight);
    }
    state.review.session_weight = state.review.weights.values().sum();
    for card in cards {
        if waits_in_session(card.queue) {
            insert_pending(&mut state.review.pending, card);
        } else {
            state.review.queue.push_back(card);
        }
    }
}

/// The learning and relearning steps a deck walks its cards through.
fn deck_steps(state: &AppState, deck_id: Id) -> DeckSteps {
    state.store.deck_steps(deck_id).unwrap_or_default()
}

/// Learning steps and preview repeats both wait for their delay, then come
/// back inside the same session.
pub const fn waits_in_session(queue: CardQueue) -> bool {
    matches!(queue, CardQueue::Learning | CardQueue::Preview)
}

const fn pending_key(card: &Card) -> (bool, i64) {
    (card.reps == 0, card.due)
}

pub(super) fn insert_pending(pending: &mut VecDeque<Card>, card: Card) {
    let index = pending
        .partition_point(|entry| pending_key(entry) < pending_key(&card));
    pending.insert(index, card);
}

/// Puts a graded learning card back into this session's pending steps.
pub(super) fn requeue_learning(state: &mut AppState, mut card: Card) {
    let cutoff = now_secs().saturating_add(
        state.review.learn_ahead_secs.unwrap_or(LEARN_AHEAD_SECS),
    );
    if card.due <= cutoff
        && state.review.queue.is_empty()
        && let Some(next) = state.review.pending.front()
        && next.due >= card.due
        && next.due.saturating_add(1) < cutoff
    {
        card.due = next.due.saturating_add(1);
    }
    insert_pending(&mut state.review.pending, card);
}

pub(super) fn take_due_learning(
    pending: &mut VecDeque<Card>,
    cutoff: i64,
) -> Option<Card> {
    let index = pending
        .iter()
        .position(|card| waits_in_session(card.queue) && card.due <= cutoff)?;
    if index == 0 {
        pending.pop_front()
    } else {
        pending.remove(index)
    }
}

fn take_learning_card(state: &mut AppState, cutoff: i64) -> bool {
    let Some(card) = take_due_learning(&mut state.review.pending, cutoff)
    else {
        return false;
    };
    state.review.seen.remove(&card.id);
    if !load_card(state, &card) {
        state.review.load_errors = state.review.load_errors.saturating_add(1);
    }
    true
}

/// Puts the next due card on the stage, or reports that the session is empty.
#[expect(
    clippy::excessive_nesting,
    reason = "queue selection mirrors the old Anki dispatcher"
)]
pub(super) fn ensure_current(state: &mut AppState) {
    let now = now_secs();
    while state.review.current.is_none() && take_learning_card(state, now) {}
    while state.review.current.is_none()
        && let Some(card) = state.review.queue.pop_front()
    {
        if state.review.seen.contains(&card.id) {
            continue;
        }
        state.review.seen.insert(card.id);
        if !load_card(state, &card) {
            state.review.load_errors =
                state.review.load_errors.saturating_add(1);
            continue;
        }
        break;
    }
    let ahead = now.saturating_add(
        state.review.learn_ahead_secs.unwrap_or(LEARN_AHEAD_SECS),
    );
    while state.review.current.is_none() && take_learning_card(state, ahead) {}

    if state.review.current.is_none() {
        clear_stage(state);
        state.review.progress_from = progress_fraction(state);
        if state.review.load_error.is_none() {
            let scope = if state.review.scope_all {
                None
            } else {
                state.selected
            };
            state.review.more_due = state
                .store
                .due_cards(scope, 1, now_secs())
                .is_ok_and(|cards| !cards.is_empty());
            state.review.study_ahead = study_ahead::offer(state);
        }
        state.decks_ui.mark_stale();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ranki_model::{Card, CardQueue, CardType, Id};

    use super::take_due_learning;

    #[test]
    fn take_due_learning_removes_a_middle_match_and_keeps_order() {
        let mut pending = VecDeque::new();
        for index in 1..=256_i64 {
            pending.push_back(Card {
                id: index,
                note_id: index,
                deck_id: 1,
                ordinal: 0,
                modified: 0,
                usn: 0,
                card_type: CardType::Learning,
                queue: CardQueue::Learning,
                due: 2_000 + index,
                interval: 0,
                factor: 0,
                reps: 1,
                lapses: 0,
                left: 1,
                original_due: 0,
                original_deck_id: 0,
                flags: 0,
                data: String::new(),
            });
        }

        if let Some(card) = pending.get_mut(128) {
            card.due = 1_000;
        }

        let taken = take_due_learning(&mut pending, 1_500).expect("due card");
        assert_eq!(taken.id, 129);
        let ids: Vec<Id> = pending.iter().map(|card| card.id).collect();
        let mut expected: Vec<Id> = (1..=256).collect();
        expected.remove(128);
        assert_eq!(ids, expected, "pending order changed");

        pending.front_mut().expect("front").due = 1_000;
        let front = take_due_learning(&mut pending, 1_500).expect("front card");
        assert_eq!(front.id, 1);
        assert_eq!(pending.front().map(|card| card.id), Some(2));
        assert!(take_due_learning(&mut pending, 1_500).is_none());
    }
}
