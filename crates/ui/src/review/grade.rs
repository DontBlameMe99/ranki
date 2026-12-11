//! Revealing the answer, grading, suspending, burying, and undoing.

use std::slice;

use ranki_model::{Card, Id, Rating, ReviewDecision, Store, StoreError};
use rune::Tx;

use crate::app::{SetAside, State as AppState, ToastKind, View};
use crate::browse::{AfterWrite, FailedGrade, Outcome, UndoBack, queue_write};

use super::{
    DEBOUNCE_SECS, Phase, UndoEntry,
    cards::{apply_loaded, autoplay, clear_stage, render_state},
    progress::{answer_millis, now_secs, progress_fraction, session_complete},
    queue::{self, ensure_current, insert_pending, requeue_learning},
    store::{
        end_store_session, reopen_store_session, sync_after_session, timing,
    },
    typing,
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
            typing::focus(state, false);
            if let (Some(card), Some(answer)) =
                (&state.review.current, &state.review.answer)
            {
                autoplay(state, answer, card.deck_id);
            }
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
    typing::focus(state, !revealing);
    if revealing {
        if let (Some(card), Some(answer)) =
            (&state.review.current, &state.review.answer)
        {
            autoplay(state, answer, card.deck_id);
        }
        tx.scroll_into_view("review-answer");
    }
    state.review.last_tick = Some(state.clock);
}

#[expect(
    clippy::too_many_lines,
    reason = "one grade: schedule it, count it, queue it, advance"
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
    // A repeat action on this card would schedule from state its own
    // pending write is about to change, and a pending undo owns the stage
    // until it reports. Both settle within a frame or two.
    if state.review.undo_in_flight
        || state.review.grade_in_flight == Some(current.id)
    {
        return;
    }
    let card = state
        .store
        .card(current.id)
        .ok()
        .flatten()
        .unwrap_or(current);
    let now = now_secs();
    let timing = timing(state, now);
    let scheduler = ranki_core::scheduler_for_card(
        &state.scheduler,
        state.store.as_ref(),
        &card,
        &timing,
    );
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
    // The grade lands on the worker: the next card stages at once, and a
    // failed write reports when it arrives. The undo entry waits without a
    // log until the write reports the one it made, so it goes on first.
    state.review.animation_seq = state.review.animation_seq.wrapping_add(1);
    state.review.answered = state.review.answered.saturating_add(1);
    if rating == Rating::Again {
        state.review.again_count = state.review.again_count.saturating_add(1);
    }
    state.review.progress_from = before;
    state.review.studied += state.review.focused_elapsed;
    let requeued = queue::waits_in_session(decision.card.queue);
    let card_id = decision.card.id;
    let before_card = card.clone();
    let generation = state.review.generation;
    let spent = state.review.focused_elapsed;
    state.review.undo.push(UndoEntry::Grade {
        card,
        revlog_id: 0,
        rating,
        spent: state.review.focused_elapsed,
    });
    state.review.grade_in_flight = Some(card_id);
    if requeued {
        state.review.seen.remove(&decision.card.id);
        requeue_learning(state, decision.card.clone());
    }
    let queued = decision;
    queue_write(state, move |store| {
        grade_outcome(
            store,
            &queued,
            card_id,
            &before_card,
            rating,
            spent,
            generation,
        )
    });
    advance_stage(state, tx);
}

/// The write one grade makes, and what its report carries.
#[expect(
    clippy::too_many_arguments,
    reason = "the report needs the grade and what answering it counted"
)]
fn grade_outcome(
    store: &mut dyn Store,
    decision: &ReviewDecision,
    card_id: Id,
    before: &Card,
    rating: Rating,
    spent: f64,
    generation: u64,
) -> Outcome {
    match store.apply_review(decision) {
        Ok(log_id) => Outcome {
            log: Some((card_id, log_id)),
            after: AfterWrite::Session,
            ..Outcome::default()
        },
        Err(error) => Outcome {
            grade_failed: Some(FailedGrade {
                generation,
                card: before.clone(),
                rating,
                spent,
            }),
            error: Some(error),
            failed: Some("save review"),
            after: AfterWrite::Session,
            ..Outcome::default()
        },
    }
}

/// Takes the staged card out of today's queues, leaving it undoable.
pub fn set_aside(state: &mut AppState, action: SetAside, tx: &mut Tx) {
    if state.view != View::Review {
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
    if state.review.undo_in_flight
        || state.review.grade_in_flight == Some(current.id)
    {
        return;
    }
    let card = state
        .store
        .card(current.id)
        .ok()
        .flatten()
        .unwrap_or(current);
    let before = progress_fraction(state);
    state.review.grade_in_flight = Some(card.id);
    let failed = match action {
        SetAside::Suspend => "suspend card",
        SetAside::Bury => "bury card",
    };
    let queued = card.clone();
    queue_write(state, move |store| {
        let written = match action {
            SetAside::Suspend => store.suspend_card(&queued),
            SetAside::Bury => store.bury_card(&queued),
        };
        match written {
            Ok(()) => Outcome {
                after: AfterWrite::Session,
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some(failed),
                after: AfterWrite::Session,
                ..Outcome::default()
            },
        }
    });
    let id = card.id;
    state.review.animation_seq = state.review.animation_seq.wrapping_add(1);
    state.review.progress_from = before;
    state.review.undo.push(UndoEntry::SetAside {
        card,
        spent: state.review.focused_elapsed,
    });
    state.review.seen.remove(&id);
    advance_stage(state, tx);
}

/// Clears the stage, moves to the next card, and ends an empty session.
fn advance_stage(state: &mut AppState, tx: &mut Tx) {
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

/// Reverses the last grade or the last suspend or bury, then the one before.
pub fn undo(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review {
        return;
    }
    // A write still owed may be the grade this undo reverses, and the log it
    // made has not landed yet. The undo waits until it reports.
    if state.browse.queue.pending() > 0 {
        return;
    }
    let Some(entry) = state.review.undo.pop() else {
        return;
    };
    let reversed = match &entry {
        UndoEntry::Grade {
            card,
            revlog_id,
            rating,
            spent,
        } => undo_answer(state, tx, card, *revlog_id, *rating, *spent),
        UndoEntry::SetAside { card, spent } => {
            undo_set_aside(state, tx, card, *spent)
        }
    };
    if !reversed {
        state.review.undo.push(entry);
    }
}

/// Deletes one review log and puts its card back on the stage.
///
/// Returns false only when the session cannot reopen, leaving the undo in
/// place. A failed write reports loudly and gives the undo back.
#[expect(
    clippy::too_many_arguments,
    reason = "undo needs the graded card, its log, its rating, and its time"
)]
fn undo_answer(
    state: &mut AppState,
    tx: &mut Tx,
    card: &Card,
    revlog_id: Id,
    rating: Rating,
    spent: f64,
) -> bool {
    let was_summary = session_complete(state);
    if was_summary && !reopen_store_session(state) {
        return false;
    }
    let queued = card.clone();
    let note_id = card.note_id;
    let generation = state.review.generation;
    state.review.undo_in_flight = true;
    queue_write(state, move |store| {
        match store.undo_review(&queued, revlog_id) {
            Ok(true) => Outcome {
                notes: vec![note_id],
                undo_landed: true,
                after: AfterWrite::Session,
                ..Outcome::default()
            },
            Ok(false) => Outcome {
                undo_landed: true,
                after: AfterWrite::Session,
                toast: Some((
                    ToastKind::Error,
                    String::from("That review is already gone"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                undo_back: Some(UndoBack::Grade {
                    card: queued.clone(),
                    revlog_id,
                    rating,
                    spent,
                    generation,
                }),
                error: Some(error),
                failed: Some("undo"),
                after: AfterWrite::Session,
                ..Outcome::default()
            },
        }
    });
    super::unwind_grade(&mut state.review, rating, spent);
    restore_stage(state, card, spent, tx);
    true
}

/// Puts a suspended or buried card back in the queue it left.
///
/// Returns false only when the session cannot reopen, leaving the undo in
/// place. A failed write reports loudly and gives the undo back.
#[expect(
    clippy::too_many_arguments,
    reason = "undo needs the card as it was and the time it held on stage"
)]
fn undo_set_aside(
    state: &mut AppState,
    tx: &mut Tx,
    card: &Card,
    spent: f64,
) -> bool {
    let was_summary = session_complete(state);
    if was_summary && !reopen_store_session(state) {
        return false;
    }
    let queued = card.clone();
    let note_id = card.note_id;
    let generation = state.review.generation;
    state.review.undo_in_flight = true;
    queue_write(state, move |store| match put_back(store, &queued) {
        Ok(()) => Outcome {
            notes: vec![note_id],
            undo_landed: true,
            after: AfterWrite::Session,
            ..Outcome::default()
        },
        Err(error) => Outcome {
            undo_back: Some(UndoBack::SetAside {
                card: queued.clone(),
                spent,
                generation,
            }),
            error: Some(error),
            failed: Some("undo"),
            after: AfterWrite::Session,
            ..Outcome::default()
        },
    });
    restore_stage(state, card, spent, tx);
    true
}

/// Puts the card back in the queue it held before the undo queueing it.
fn put_back(store: &mut dyn Store, card: &Card) -> Result<(), StoreError> {
    let mut reloaded = store
        .card(card.id)?
        .ok_or_else(|| StoreError::NotFound(format!("card {}", card.id)))?;
    reloaded.queue = card.queue;
    store.update_card(&reloaded, now_secs())
}

/// Takes the failed grade back out of its session: its undo entry goes,
/// its counted answer unwinds, and the card waits in the queues again.
/// A report from an older session changes nothing here.
pub fn reconcile_failed_grade(state: &mut AppState, failed: &FailedGrade) {
    if failed.generation != state.review.generation {
        return;
    }
    if state.review.grade_in_flight == Some(failed.card.id) {
        state.review.grade_in_flight = None;
    }
    if let Some(position) = state.review.undo.iter().position(|entry| {
        matches!(
            entry,
            UndoEntry::Grade { card, revlog_id: 0, .. } if card.id == failed.card.id
        )
    }) {
        let _ = state.review.undo.remove(position);
    }
    state.review.answered = state.review.answered.saturating_sub(1);
    if failed.rating == Rating::Again {
        state.review.again_count = state.review.again_count.saturating_sub(1);
    }
    state.review.studied = (state.review.studied - failed.spent).max(0.0);
    if !state.review.session_open && !reopen_store_session(state) {
        return;
    }
    super::restore_cards(state, slice::from_ref(&failed.card));
}

/// Takes `card` off the stage and puts it back in the queues it came
/// from, leaving every other undo entry and the weights where they are.
pub fn unstage(state: &mut AppState, card: &Card) {
    if state
        .review
        .current
        .as_ref()
        .is_none_or(|staged| staged.id != card.id)
    {
        return;
    }
    let staged = state.review.current.take().unwrap_or_else(|| card.clone());
    clear_stage(state);
    // The staged card carries the scheduling the failed undo did not roll
    // back, so that is what goes back into the queues.
    if queue::waits_in_session(staged.queue) {
        insert_pending(&mut state.review.pending, staged);
    } else {
        // A graded card leaves today's session. Marking it seen keeps the
        // next staging pass from putting it straight back on stage.
        state.review.seen.insert(staged.id);
        state.review.queue.push_front(staged);
    }
    ensure_current(state);
}

/// Puts an undone card back on the stage and sends its replacement to the queue.
#[expect(
    clippy::too_many_arguments,
    reason = "the restore needs the card, its time, the state, and the sender"
)]
fn restore_stage(state: &mut AppState, card: &Card, spent: f64, tx: &mut Tx) {
    let before = progress_fraction(state);
    state.review.progress_from = before;
    if let Some(current) = state.review.current.clone() {
        requeue_displaced(state, current, card.id);
    }
    state.review.pending.retain(|entry| entry.id != card.id);
    state.review.seen.remove(&card.id);
    let Some(restored) = state.store.card(card.id).ok().flatten() else {
        state.toast(ToastKind::Error, "Could not reload the undone card");
        return;
    };
    let Some(loaded) = render_state(state, &restored) else {
        return;
    };
    state.review.animation_seq = state.review.animation_seq.wrapping_add(1);
    apply_loaded(state, &restored, loaded);
    state.review.last_grade_at = None;
    state.review.focused_elapsed = spent;
    if state.review.session_dirty {
        state.review.session_dirty = false;
        sync_after_session(state, tx);
    }
}

/// Returns the card an undo pushed off the stage to the queue it came from.
fn requeue_displaced(state: &mut AppState, displaced: Card, restored: Id) {
    state.review.seen.remove(&displaced.id);
    state
        .review
        .pending
        .retain(|entry| entry.id != displaced.id);
    if displaced.id == restored {
        return;
    }
    if queue::waits_in_session(displaced.queue) {
        insert_pending(&mut state.review.pending, displaced);
    } else {
        state.review.queue.push_front(displaced);
    }
}
