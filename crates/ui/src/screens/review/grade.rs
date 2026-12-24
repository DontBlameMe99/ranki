use std::slice;

use ranki_core::Store;
use ranki_model::{Card, Id, Rating, ReviewDecision, StoreError};
use rune::Tx;

use crate::theme::Space;

use crate::app::{SetAside, State as AppState, ToastKind, View, now_secs};
use crate::browse::{AfterWrite, FailedGrade, Outcome, UndoBack, queue_write};

use super::{
    DEBOUNCE_SECS, Phase, UndoEntry,
    cards::{apply_loaded, autoplay, clear_stage, render_state},
    progress::{answer_millis, progress_fraction, session_complete},
    queue::{self, ensure_current, insert_pending, requeue_learning},
    store::{
        end_store_session, reopen_store_session, sync_after_session, timing,
    },
    typing,
};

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
            scroll_to_answer(state, tx);
        }
        Phase::Answer => grade(state, Rating::Good, tx),
    }
}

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
        scroll_to_answer(state, tx);
    }
    state.review.last_tick = Some(state.clock);
}

fn scroll_to_answer(state: &AppState, tx: &mut Tx) {
    if super::view::answer_taller_than_stage(state) {
        tx.scroll_key_to("review-answer", Space::BLOCK.px());
    } else {
        tx.scroll_into_view("review-answer");
    }
}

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
    if state.review.undo_in_flight()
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
    let Some(decision) = schedule_decision(state, &card, rating) else {
        return;
    };
    let before = progress_fraction(state);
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
        GradeRecord {
            decision: queued,
            card_id,
            before: &before_card,
            rating,
            spent,
            generation,
        }
        .write(store)
    });
    advance_stage(state, tx);
}

struct GradeRecord<'a> {
    decision: ReviewDecision,
    card_id: Id,
    before: &'a Card,
    rating: Rating,
    spent: f64,
    generation: u64,
}

impl GradeRecord<'_> {
    fn write(self, store: &mut dyn Store) -> Outcome {
        let card_id = self.card_id;
        let before = self.before;
        let rating = self.rating;
        let spent = self.spent;
        let generation = self.generation;
        match store.apply_review(&self.decision) {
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
}

fn schedule_decision(
    state: &mut AppState,
    card: &Card,
    rating: Rating,
) -> Option<ReviewDecision> {
    let now = now_secs();
    let timing = timing(state, now);
    let scheduler =
        ranki_core::StoreScheduler::new(&state.scheduler, state.store.as_ref())
            .for_card(card, &timing);
    let last_review = state.store.last_review_secs(card.id).unwrap_or(None);
    let answer_ms = answer_millis(state.review.focused_elapsed);
    scheduler
        .schedule_timed(
            card,
            ranki_core::ReviewAnswer::new(
                rating,
                ranki_core::ReviewTime::new(timing, last_review),
            )
            .with_answer_ms(answer_ms),
        )
        .or_else(|| {
            state.toast(
                ToastKind::Error,
                "This card is no longer due. Refresh the collection.",
            );
            state.review.phase = Phase::Question;
            state.review.last_tick = Some(state.clock);
            None
        })
}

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
    if state.review.undo_in_flight()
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
                after: AfterWrite::Session,
                ..Outcome::failed(error, failed)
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

fn advance_stage(state: &mut AppState, tx: &mut Tx) {
    state.review.focused_elapsed = 0.0;
    state.review.current = None;
    clear_stage(state);
    state.review.last_grade_at = Some(state.clock);
    state.review.last_tick = None;
    ensure_current(state);
    if session_complete(state) {
        state.review.set_session_dirty(true);
        end_store_session(state);
        sync_after_session(state, tx);
    }
}

pub fn undo(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review {
        return;
    }
    if state.browse_writes_pending() {
        return;
    }
    let Some(entry) = state.review.undo.pop() else {
        return;
    };
    let reversed = match &entry {
        UndoEntry::Grade { .. } => undo_answer(state, tx, &entry),
        UndoEntry::SetAside { .. } => undo_set_aside(state, tx, &entry),
    };
    if !reversed {
        state.review.undo.push(entry);
    }
}

fn undo_answer(state: &mut AppState, tx: &mut Tx, entry: &UndoEntry) -> bool {
    let UndoEntry::Grade {
        card,
        revlog_id: entry_log,
        rating: entry_rating,
        spent: entry_spent,
    } = entry
    else {
        return false;
    };
    let revlog_id = *entry_log;
    let rating = *entry_rating;
    let spent = *entry_spent;
    let was_summary = session_complete(state);
    if was_summary && !reopen_store_session(state) {
        return false;
    }
    let queued = card.clone();
    let note_id = card.note_id;
    let generation = state.review.generation;
    state.review.set_undo_in_flight(true);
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
    restore_stage(state, tx, entry);
    true
}

fn undo_set_aside(
    state: &mut AppState,
    tx: &mut Tx,
    entry: &UndoEntry,
) -> bool {
    let UndoEntry::SetAside { card, spent } = entry else {
        return false;
    };
    let spent = *spent;
    let was_summary = session_complete(state);
    if was_summary && !reopen_store_session(state) {
        return false;
    }
    let queued = card.clone();
    let note_id = card.note_id;
    let generation = state.review.generation;
    state.review.set_undo_in_flight(true);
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
    restore_stage(state, tx, entry);
    true
}

fn put_back(store: &mut dyn Store, card: &Card) -> Result<(), StoreError> {
    let mut reloaded = store
        .card(card.id)?
        .ok_or_else(|| StoreError::NotFound(format!("card {}", card.id)))?;
    reloaded.queue = card.queue;
    store.update_card(&reloaded, now_secs())
}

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
    if !state.review.session_open() && !reopen_store_session(state) {
        return;
    }
    super::restore_cards(state, slice::from_ref(&failed.card));
}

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
    if queue::waits_in_session(staged.queue) {
        insert_pending(&mut state.review.pending, staged);
    } else {
        state.review.seen.insert(staged.id);
        state.review.queue.push_front(staged);
    }
    ensure_current(state);
}

fn restore_stage(state: &mut AppState, tx: &mut Tx, entry: &UndoEntry) {
    let (card, spent) = match entry {
        UndoEntry::Grade { card, spent, .. }
        | UndoEntry::SetAside { card, spent } => (card, *spent),
    };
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
    if state.review.session_dirty() {
        state.review.set_session_dirty(false);
        sync_after_session(state, tx);
    }
}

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
