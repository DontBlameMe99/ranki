mod cards;
mod grade;
mod progress;
mod queue;
mod session;
mod store;
mod typing;
mod view;

use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::take;

use ranki_model::{Card, Id, Note, Rating};
use rune::{TextEdit, Tx};

use crate::{
    app::{State as AppState, UiAction, View},
    card_view, study_ahead,
};

use self::{
    cards::clear_stage,
    grade::{grade, set_aside, toggle_reveal, undo},
    progress::{session_complete, session_elapsed, whole_seconds},
    queue::{ensure_current, insert_pending, waits_in_session},
    session::{end, study_again},
    store::reopen_store_session,
};

pub use self::{
    grade::{reconcile_failed_grade, reveal, unstage},
    session::{next_deck, reload_stage_for, resume, start},
    store::{end_store_session, sync_after_session},
    view::toast_clearance,
    view::view as render,
};

const LEARN_AHEAD_SECS: i64 = 20 * 60;
const DEBOUNCE_SECS: f64 = 0.12;
const MAX_REVIEW_TIME: f64 = 60.0;

pub fn space_settled(state: &AppState) -> bool {
    state
        .review
        .ended_at
        .is_none_or(|at| state.clock - at >= DEBOUNCE_SECS)
}

fn occlusion_card(state: &AppState) -> bool {
    state
        .review
        .question
        .as_ref()
        .is_some_and(|card| card.occlusion.is_some())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Question,
    Answer,
}

pub enum UndoEntry {
    Grade {
        card: Card,
        revlog_id: Id,
        rating: Rating,
        spent: f64,
    },
    SetAside {
        card: Card,
        spent: f64,
    },
}

#[derive(Default)]
pub struct State {
    pub queue: VecDeque<Card>,
    pub pending: VecDeque<Card>,
    pub seen: HashSet<Id>,
    pub current: Option<Card>,
    pub note: Option<Note>,
    pub question: Option<card_view::Rendered>,
    pub answer: Option<card_view::Rendered>,
    pub typed: TextEdit,
    pub phase: Phase,
    pub focused_elapsed: f64,
    pub last_tick: Option<f64>,
    pub last_grade_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub answered: usize,
    pub weights: HashMap<Id, usize>,
    pub session_weight: usize,
    pub again_count: usize,
    scope_all: bool,
    pub studied: f64,
    pub progress_from: f32,
    pub undo: Vec<UndoEntry>,
    pub previews: [i32; 4],
    pub animation_seq: u64,
    session_open: bool,
    session_dirty: bool,
    undo_flight: bool,
    sync_owed: bool,
    more_due_due: bool,
    pub generation: u64,
    pub grade_in_flight: Option<Id>,

    pub study_ahead: Option<Id>,
    pub load_errors: usize,
    pub load_error: Option<String>,
    pub learn_ahead_secs: Option<i64>,
    shown_seconds: u64,
}

impl State {
    pub const fn scope_all(&self) -> bool {
        self.scope_all
    }
    pub const fn set_scope_all(&mut self, on: bool) {
        self.scope_all = on;
    }
    pub const fn session_dirty(&self) -> bool {
        self.session_dirty
    }

    pub const fn set_session_dirty(&mut self, dirty: bool) {
        self.session_dirty = dirty;
    }

    pub const fn session_open(&self) -> bool {
        self.session_open
    }

    pub const fn set_session_open(&mut self, open: bool) {
        self.session_open = open;
    }

    pub const fn undo_in_flight(&self) -> bool {
        self.undo_flight
    }

    pub const fn set_undo_in_flight(&mut self, in_flight: bool) {
        self.undo_flight = in_flight;
    }

    pub const fn sync_owed(&self) -> bool {
        self.sync_owed
    }

    pub const fn set_sync_owed(&mut self, owed: bool) {
        self.sync_owed = owed;
    }

    pub const fn more_due(&self) -> bool {
        self.more_due_due
    }

    pub const fn set_more_due(&mut self, more_due: bool) {
        self.more_due_due = more_due;
    }
}

pub fn tick(state: &mut AppState, now: f64) -> bool {
    state.ui_review_tick(now)
}

fn unwind_grade(state: &mut State, rating: Rating, spent: f64) {
    state.answered = state.answered.saturating_sub(1);
    if rating == Rating::Again {
        state.again_count = state.again_count.saturating_sub(1);
    }
    state.studied = (state.studied - spent).max(0.0);
}

pub fn forget_cards(
    state: &mut AppState,
    ids: &[Id],
    unwind_grades: bool,
) -> Vec<Card> {
    let mut undo = Vec::new();
    let entries = take(&mut state.review.undo);
    for entry in entries {
        let (card_id, grade) = match &entry {
            UndoEntry::Grade {
                card,
                rating,
                spent,
                ..
            } => (card.id, Some((*rating, *spent))),
            UndoEntry::SetAside { card, .. } => (card.id, None),
        };
        match (ids.contains(&card_id), grade) {
            (true, Some((rating, spent))) if unwind_grades => {
                unwind_grade(&mut state.review, rating, spent);
            }
            (true, _) => {}
            (false, _) => undo.push(entry),
        }
    }
    state.review.undo = undo;
    let mut dropped = Vec::new();
    state.review.queue.retain(|card| {
        let keep = !ids.contains(&card.id);
        if !keep {
            dropped.push(card.clone());
        }
        keep
    });
    state.review.pending.retain(|card| {
        let keep = !ids.contains(&card.id);
        if !keep {
            dropped.push(card.clone());
        }
        keep
    });
    let staged = state
        .review
        .current
        .as_ref()
        .is_some_and(|card| ids.contains(&card.id));
    if staged && let Some(card) = state.review.current.take() {
        dropped.push(card);
    }
    for card in &dropped {
        if let Some(weight) = state.review.weights.get(&card.id).copied() {
            state.review.session_weight =
                state.review.session_weight.saturating_sub(weight);
        }
    }
    if staged {
        clear_stage(state);
        ensure_current(state);
    }
    dropped
}

pub fn restore_cards(state: &mut AppState, cards: &[Card]) {
    if cards.is_empty() {
        return;
    }
    for card in cards {
        state.review.seen.remove(&card.id);
        if let Some(weight) = state.review.weights.get(&card.id).copied() {
            state.review.session_weight =
                state.review.session_weight.saturating_add(weight);
        }
        if waits_in_session(card.queue) {
            insert_pending(&mut state.review.pending, card.clone());
        } else {
            state.review.queue.push_back(card.clone());
        }
    }
    if state.review.session_open() && state.review.current.is_none() {
        ensure_current(state);
    }
}

pub fn handle(state: &mut AppState, action: &UiAction, tx: &mut Tx) {
    if state.view != View::Review && action != &UiAction::NextDeck {
        return;
    }
    if action == &UiAction::Reveal {
        reveal(state, tx);
    } else if action == &UiAction::Space {
        let caught_up = state.review.current.is_none()
            && (session_complete(state)
                || (state.review.answered == 0
                    && state.review.load_errors == 0
                    && state.review.load_error.is_none()));
        let settled = state
            .review
            .last_grade_at
            .is_none_or(|last| state.clock - last >= DEBOUNCE_SECS);
        if caught_up && settled {
            end(state, tx);
        } else {
            reveal(state, tx);
        }
    } else if let UiAction::Grade(rating) = &action {
        grade(state, *rating, tx);
    } else if let UiAction::SetAside(kind) = &action {
        set_aside(state, *kind, tx);
    } else if action == &UiAction::Retry {
        toggle_reveal(state, tx);
    } else if action == &UiAction::Undo {
        undo(state, tx);
    } else if action == &UiAction::StudyAgain {
        if state.review.current.is_none()
            && (state.review.answered > 0
                || state.review.load_errors > 0
                || state.review.load_error.is_some())
        {
            study_again(state, tx);
        }
    } else if action == &UiAction::StudyAhead {
        if let Some(deck) = state.review.study_ahead {
            study_ahead::open(state, deck);
        }
    } else if action == &UiAction::EndSession {
        end(state, tx);
    } else if action == &UiAction::EditCard {
        edit_card(state, tx);
    } else if action == &UiAction::NextDeck {
        next_deck(state, tx);
    }
}

fn edit_card(state: &mut AppState, tx: &mut Tx) {
    let Some(card) = state.review.current.clone() else {
        return;
    };
    end_store_session(state);
    if state.edit_note(card.id, card.note_id) {
        tx.instant();
    }
    if state.view != View::AddCard {
        let _ = reopen_store_session(state);
    }
}

impl AppState {
    pub fn ui_review_tick(&mut self, now: f64) -> bool {
        let Some(last) = self.review.last_tick else {
            self.review.last_tick = Some(now);
            return false;
        };
        let delta = (now - last).max(0.0);
        self.review.last_tick = Some(now);
        if self.view == View::Review && self.review.current.is_some() {
            self.review.focused_elapsed =
                (self.review.focused_elapsed + delta).min(MAX_REVIEW_TIME);
        }
        let seconds = whole_seconds(session_elapsed(self));
        let changed = seconds != self.review.shown_seconds;
        self.review.shown_seconds = seconds;
        changed && session_complete(self)
    }
}
