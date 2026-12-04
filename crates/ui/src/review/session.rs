//! Starting, restarting, and leaving a study session.

use std::collections::HashMap;

use ranki_model::Id;
use rune::Tx;

use crate::app::{State as AppState, ToastKind, View};

use super::{
    Phase, State,
    cards::{apply_loaded, clear_stage, render_state},
    progress::now_secs,
    queue::{ensure_current, seed_session},
    store::{begin_store_session, end_store_session, reopen_store_session},
};

/// Starts a session for one deck, or every deck when `deck` is `None`.
pub fn start(state: &mut AppState, deck: Option<Id>, tx: &mut Tx) {
    let scope_all = deck.is_none();
    if let Err(error) = begin_store_session(state) {
        state.toast(
            ToastKind::Error,
            format!("Could not open study session: {error}"),
        );
        return;
    }
    let session_open = state.review.session_open;
    state.review = State {
        scope_all,
        session_open,
        ..State::default()
    };
    if let Some(id) = deck
        && state.decks.iter().any(|item| item.id == id)
    {
        state.selected = Some(id);
    }
    let scope = if scope_all { None } else { deck };
    let now = now_secs();
    state.review.learn_ahead_secs = state.store.learn_ahead_secs().ok();
    match state
        .store
        .due_cards(scope, state.options.review_batch_size, now)
    {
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

/// Restarts the session the summary just ended, with the same scope.
pub fn study_again(state: &mut AppState, tx: &mut Tx) {
    let deck = if state.review.scope_all {
        None
    } else {
        state
            .selected
            .filter(|id| state.decks.iter().any(|d| d.id == *id))
    };
    start(state, deck, tx);
}

/// Moves to the next deck with cards due, matching the `n` shortcut.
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

/// Returns to the study screen after an edit that started there.
///
/// The form closes the store session, so a live stage reopens it. A stage that
/// draws cards of the edited note `note` is rendered again, and the screen
/// shows whatever the session has left: the next card, the summary, or the
/// caught-up panel.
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

/// Reads the staged card again, so the stage draws the note an edit saved.
fn reload_stage(state: &mut AppState) {
    let Some(staged) = state.review.current.clone() else {
        return;
    };
    let card = state.store.card(staged.id).ok().flatten().unwrap_or(staged);
    if let Some(loaded) = render_state(state, &card) {
        apply_loaded(state, &card, loaded);
    }
}

/// Re-reads the stage when an edit changed the note it draws, so the study
/// screen shows the new note type instead of the template it staged.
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

/// Leaves the study screen and clears everything owned by the session.
pub fn end(state: &mut AppState, tx: &mut Tx) {
    end_store_session(state);
    state.review.queue.clear();
    state.review.pending.clear();
    state.review.current = None;
    clear_stage(state);
    state.review.last_grade = None;
    state.review.session_dirty = false;
    state.review.phase = Phase::Question;
    state.review.last_tick = None;
    state.review.ended_at = Some(state.clock);
    state.goto(View::Decks, tx);
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, StockModelKind, Store, UiView};
    use rune::{Env, Runtime};

    use super::{end, start};
    use crate::{
        Options,
        app::{self, Launch, State, View},
    };

    #[test]
    fn ending_a_session_saves_the_decks_screen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Seeded").expect("deck");
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec!["Question?".to_owned(), "Answer!".to_owned()],
            tags: Vec::new(),
        };
        store.add_note(&note).expect("note");

        let saved = Arc::new(Mutex::new(None));
        let capture = Arc::clone(&saved);
        let state = State::launch(Launch {
            store: Box::new(store),
            options: Options::default(),
            save_settings: Arc::new(move |settings| {
                *capture.lock().expect("save lock") =
                    Some(settings.ui_state.view);
                Ok(())
            }),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        let mut rt = Runtime::new(
            state,
            app::view,
            (1280.0, 800.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.update(|state, tx| start(state, None, tx));
        assert_eq!(rt.state.view, View::Review);
        rt.update(end);
        assert_eq!(rt.state.view, View::Decks);
        assert!(rt.state.review.queue.is_empty());
        assert_eq!(*saved.lock().expect("saved view"), Some(UiView::Decks));
    }
}
