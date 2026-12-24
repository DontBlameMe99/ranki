use std::collections::HashMap;

use ranki_model::Id;
use rune::Tx;

use crate::app::{State as AppState, ToastKind, View, now_secs};

use super::{
    Phase, State,
    cards::{apply_loaded, clear_stage, render_state},
    queue::{ensure_current, seed_session},
    store::{begin_store_session, end_store_session, reopen_store_session},
};

pub fn start(state: &mut AppState, deck: Option<Id>, tx: &mut Tx) {
    let scope_all = deck.is_none();
    if let Err(error) = begin_store_session(state) {
        state.toast(
            ToastKind::Error,
            format!("Could not open study session: {error}"),
        );
        return;
    }
    let session_open = state.review.session_open();
    state.review_seq = state.review_seq.wrapping_add(1);
    let generation = state.review_seq;
    state.review = State {
        generation,
        ..State::default()
    };
    state.review.set_scope_all(scope_all);
    state.review.set_session_open(session_open);

    state.browse_clear_undo();
    if let Some(id) = deck
        && state.decks.iter().any(|item| item.id == id)
    {
        state.selected = Some(id);
    }
    let scope = if scope_all { None } else { deck };
    let now = now_secs();
    state.review.learn_ahead_secs = state.store.learn_ahead_secs().ok();
    let query = scope.map_or_else(
        || ranki_model::DueCardsQuery::all(state.options.review_batch_size),
        |id| {
            ranki_model::DueCardsQuery::deck(
                id,
                state.options.review_batch_size,
            )
        },
    );
    match state.store.due_cards(query, now) {
        Ok(cards) => seed_session(state, cards),
        Err(error) => {
            state.review.load_error = Some(error.to_string());
            state.toast(
                ToastKind::Error,
                format!("Could not load cards: {error}"),
            );
        }
    }
    state.goto(View::Review, tx);
    ensure_current(state);
}

pub fn study_again(state: &mut AppState, tx: &mut Tx) {
    let deck = if state.review.scope_all() {
        None
    } else {
        state
            .selected
            .filter(|id| state.decks.iter().any(|d| d.id == *id))
    };
    start(state, deck, tx);
}

pub fn next_deck(state: &mut AppState, tx: &mut Tx) {
    let now = now_secs();
    let totals = state
        .store
        .deck_stats(now)
        .ok()
        .map(|rows| rows.into_iter().collect::<HashMap<_, _>>());
    let next = state.decks.iter().find_map(|deck| {
        if state.selected == Some(deck.id) {
            return None;
        }
        let counts = match &totals {
            Some(by_id) => by_id.get(&deck.id).copied().unwrap_or_default(),
            None => state.store.stats(Some(deck.id), now).ok()?,
        };
        let due = counts
            .new_cards
            .saturating_add(counts.learning_cards)
            .saturating_add(counts.review_cards);
        (due > 0).then_some(deck.id)
    });
    if let Some(id) = next {
        start(state, Some(id), tx);
    }
}

pub fn resume(state: &mut AppState, note: Id, tx: &mut Tx) {
    if state.review.current.is_some() {
        let _ = reopen_store_session(state);
    }
    if state
        .review
        .note
        .as_ref()
        .is_some_and(|staged| staged.id == note)
    {
        reload_stage(state);
    }
    state.goto(View::Review, tx);
}

fn reload_stage(state: &mut AppState) {
    let Some(staged) = state.review.current.clone() else {
        return;
    };
    let card = state.store.card(staged.id).ok().flatten().unwrap_or(staged);
    if let Some(loaded) = render_state(state, &card) {
        apply_loaded(state, &card, loaded);
    }
}

pub fn reload_stage_for(state: &mut AppState, notes: &[Id]) {
    if state
        .review
        .note
        .as_ref()
        .is_some_and(|staged| notes.contains(&staged.id))
    {
        reload_stage(state);
    }
}

pub fn end(state: &mut AppState, tx: &mut Tx) {
    end_store_session(state);
    state.review.queue.clear();
    state.review.pending.clear();
    state.review.current = None;
    clear_stage(state);
    state.review.undo.clear();
    state.review.set_session_dirty(false);
    state.review.phase = Phase::Question;
    state.review.last_tick = None;
    state.review.ended_at = Some(state.clock);
    state.goto(View::Decks, tx);
}
