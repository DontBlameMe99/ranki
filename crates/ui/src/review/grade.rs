//! Revealing the answer, grading a card, and undoing the last grade.

use ranki_model::{CardQueue, Rating};
use rune::Tx;

use crate::app::{State as AppState, ToastKind, View};

use super::{
    DEBOUNCE_SECS, Phase, UndoEntry,
    cards::{apply_loaded, clear_stage, render_state},
    progress::{answer_millis, now_secs, progress_fraction, session_complete},
    queue::{ensure_current, insert_pending, requeue_learning},
    store::{
        end_store_session, record_write, reopen_store_session,
        sync_after_session, timing,
    },
};

/// Shows the answer, or grades `Good` when the answer is already visible.
pub fn reveal(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review || state.review.current.is_none() {
        return;
    }
    match state.review.phase {
        Phase::Question => {
            tx.instant();
            state.review.phase = Phase::Answer;
            state.review.last_tick = Some(state.clock);
            tx.scroll_into_view("review-answer");
        }
        Phase::Answer => grade(state, Rating::Good, tx),
    }
}

/// The `r` shortcut flips the stage without grading.
pub fn toggle_reveal(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review || state.review.current.is_none() {
        return;
    }
    tx.instant();
    let revealing = state.review.phase == Phase::Question;
    state.review.phase = match state.review.phase {
        Phase::Question => Phase::Answer,
        Phase::Answer => Phase::Question,
    };
    if revealing {
        tx.scroll_into_view("review-answer");
    }
    state.review.last_tick = Some(state.clock);
}

#[expect(
    clippy::too_many_lines,
    reason = "one grade writes one review and advances the queue"
)]
pub fn grade(state: &mut AppState, rating: Rating, tx: &mut Tx) {
    if state.view != View::Review {
        return;
    }
    if state.review.phase != Phase::Answer {
        reveal(state, tx);
        return;
    }
    let Some(current) = state.review.current.clone() else {
        return;
    };
    if state
        .review
        .last_grade_at
        .is_some_and(|last| state.clock - last < DEBOUNCE_SECS)
    {
        return;
    }
    let card = state
        .store
        .card(current.id)
        .ok()
        .flatten()
        .unwrap_or(current);
    let max_taken = state.store.max_taken_secs(card.deck_id).unwrap_or(60);
    let scheduler = state
        .scheduler
        .with_steps(&state.review.steps)
        .with_max_taken_secs(max_taken);
    let now = now_secs();
    let timing = timing(state, now);
    let last_review = state.store.last_review_secs(card.id).unwrap_or(None);
    let answer_ms = answer_millis(state.review.focused_elapsed);
    let Some(decision) = scheduler.schedule_timed(
        &card,
        rating,
        &timing,
        last_review,
        answer_ms,
    ) else {
        state.toast(
            ToastKind::Error,
            "This card is no longer due. Refresh the collection.",
        );
        state.review.phase = Phase::Question;
        state.review.last_tick = Some(state.clock);
        return;
    };
    let before = progress_fraction(state);
    let log_id = match state.store.apply_review(&decision) {
        Ok(id) => id,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not save review: {error}"),
            );
            return;
        }
    };

    state.review.animation_seq = state.review.animation_seq.wrapping_add(1);
    record_write(state);
    state.review.answered = state.review.answered.saturating_add(1);
    if rating == Rating::Again {
        state.review.again_count = state.review.again_count.saturating_add(1);
    }
    state.review.progress_from = before;
    state.review.studied += state.review.focused_elapsed;
    let requeued = decision.card.queue == CardQueue::Learning;
    if !requeued {
        state.review.completed = state.review.completed.saturating_add(1);
    }
    state.review.last_grade = Some(UndoEntry {
        card,
        revlog_id: log_id,
        rating,
        spent: state.review.focused_elapsed,
        requeued,
    });
    if requeued {
        state.review.seen.remove(&decision.card.id);
        requeue_learning(state, decision.card);
    }
    state.review.focused_elapsed = 0.0;
    state.review.current = None;
    clear_stage(state);
    state.review.last_grade_at = Some(state.clock);
    state.review.last_tick = None;
    ensure_current(state);
    if session_complete(state) {
        state.review.session_dirty = true;
        end_store_session(state);
        sync_after_session(state, tx);
    }
}

/// Reverses the last grade and restores the card that was on the stage.
#[expect(
    clippy::excessive_nesting,
    reason = "undo restores the previous stage, queue, and store session in one step"
)]
pub fn undo_grade(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review {
        return;
    }
    let Some(entry) = state.review.last_grade.clone() else {
        return;
    };
    let was_summary = session_complete(state);
    if was_summary && !reopen_store_session(state) {
        return;
    }
    match state.store.undo_review(&entry.card, entry.revlog_id) {
        Ok(false) => {
            if was_summary {
                end_store_session(state);
            }
            state.review.last_grade = None;
            state.toast(ToastKind::Error, "That review is already gone");
        }
        Ok(true) => {
            record_write(state);
            let before = progress_fraction(state);
            state.review.last_grade = None;
            state.review.answered = state.review.answered.saturating_sub(1);
            if entry.rating == Rating::Again {
                state.review.again_count =
                    state.review.again_count.saturating_sub(1);
            }
            state.review.progress_from = before;
            if let Some(current) = state.review.current.clone() {
                state.review.seen.remove(&current.id);
                state.review.pending.retain(|card| card.id != current.id);
                if current.id != entry.card.id {
                    if current.queue == CardQueue::Learning {
                        insert_pending(&mut state.review.pending, current);
                    } else {
                        state.review.queue.push_front(current);
                    }
                }
            }
            state.review.pending.retain(|card| card.id != entry.card.id);
            if !entry.requeued {
                state.review.completed =
                    state.review.completed.saturating_sub(1);
            }
            state.review.seen.remove(&entry.card.id);
            let Some(restored) = state.store.card(entry.card.id).ok().flatten()
            else {
                state.toast(
                    ToastKind::Error,
                    "Could not reload the undone card",
                );
                return;
            };
            let Some(loaded) = render_state(state, &restored) else {
                return;
            };
            state.review.animation_seq =
                state.review.animation_seq.wrapping_add(1);
            apply_loaded(state, &restored, loaded);
            state.review.last_grade_at = None;
            state.review.focused_elapsed = entry.spent;
            state.review.studied =
                (state.review.studied - entry.spent).max(0.0);
            if state.review.session_dirty {
                state.review.session_dirty = false;
                sync_after_session(state, tx);
            }
        }
        Err(error) => {
            if was_summary {
                end_store_session(state);
            }
            state.toast(ToastKind::Error, format!("Could not undo: {error}"));
        }
    }
}
