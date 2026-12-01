//! Deck actions: create, rename, remove, fold, study, and action routing.

use std::collections::HashSet;

use ranki_model::Id;
use rune::{TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, UiAction};

use super::{refresh, tree::due_total};

pub(super) fn open_create(state: &mut AppState) {
    state.decks_ui.create_open = true;
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
}

pub(super) fn start_rename(state: &mut AppState, id: Id) {
    if let Some(deck) = state.decks.iter().find(|deck| deck.id == id) {
        state.decks_ui.rename = Some(id);
        state.decks_ui.rename_edit = TextEdit::new(deck.name.clone());
    }
}

pub(super) fn submit_create(state: &mut AppState, _tx: &mut Tx) {
    let name = state.decks_ui.create_edit.text.trim().to_owned();
    if name.is_empty() {
        state.decks_ui.create_error =
            Some(String::from("Deck name cannot be empty"));
        return;
    }
    match state.store.create_deck(&name) {
        Ok(deck) => {
            for (index, _) in deck.name.match_indices("::") {
                if let Some(prefix) = deck.name.get(..index) {
                    let _ = state.expanded.insert(prefix.to_owned());
                }
            }
            state.decks_ui.create_edit = TextEdit::new("");
            state.decks_ui.create_error = None;
            state.decks_ui.create_open = false;
            state.reload_collection();
            refresh(state);
            state.selected = Some(deck.id);
            state.add.deck_id = Some(deck.id);
            state.toast(ToastKind::Success, "Deck created");
            state.persist_ui();
        }
        Err(error) => {
            state.clear_toast_if(None);
            state.decks_ui.create_error =
                Some(format!("Could not create deck: {error}"));
        }
    }
}

pub(super) fn submit_rename(state: &mut AppState, id: Id, _tx: &mut Tx) {
    let name = state.decks_ui.rename_edit.text.trim().to_owned();
    if name.is_empty() {
        state.toast(ToastKind::Error, "Deck name cannot be empty");
        return;
    }
    let old = state
        .decks
        .iter()
        .find(|deck| deck.id == id)
        .map(|deck| deck.name.clone());
    match state.store.rename_deck(id, &name) {
        Ok(_) => {
            state.decks_ui.rename = None;
            if let Some(old) = old {
                rename_expanded_paths(state, &old, &name);
            }
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Deck renamed");
            state.persist_ui();
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not rename deck: {error}"),
            );
        }
    }
}

fn rename_expanded_paths(state: &mut AppState, old: &str, new: &str) {
    if old == new {
        return;
    }
    let prefix = format!("{old}::");
    let mut renamed = HashSet::with_capacity(state.expanded.len());
    for path in state.expanded.drain() {
        if path == old {
            let _ = renamed.insert(new.to_owned());
        } else if let Some(rest) = path.strip_prefix(&prefix) {
            let _ = renamed.insert(format!("{new}::{rest}"));
        } else {
            let _ = renamed.insert(path);
        }
    }
    state.expanded = renamed;
}

/// Removes a deck after its confirmation and refreshes the screen.
pub fn remove_deck(state: &mut AppState, id: Id, _tx: &mut Tx) {
    match state.store.remove_deck(id) {
        Ok(()) => {
            state.confirmation = None;
            state.toast(ToastKind::Success, "Deck removed");
            state.reload_collection();
            refresh(state);
            if state.selected == Some(id) {
                state.selected = None;
            }
            state.persist_ui();
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove deck: {error}"),
            );
        }
    }
}

pub(super) fn toggle_deck(state: &mut AppState, path: String) {
    if !state.expanded.remove(&path) {
        let _ = state.expanded.insert(path);
    }
    state.decks_ui.menu = None;
    state.decks_ui.invalidate();
    state.persist_ui();
}

pub(super) fn study(state: &mut AppState, id: Option<Id>, tx: &mut Tx) {
    state.decks_ui.menu = None;
    if let Some(deck) = id
        && nothing_due(state, deck)
    {
        crate::study_ahead::open(state, deck);
        return;
    }
    crate::review::start(state, id, tx);
}

/// Whether a deck row shows no work at all for today.
fn nothing_due(state: &AppState, deck: Id) -> bool {
    let Some(index) = state.decks.iter().position(|item| item.id == deck)
    else {
        return false;
    };
    state
        .decks_ui
        .stats
        .get(index)
        .copied()
        .is_some_and(|stats| due_total(stats) == 0 && stats.total_cards > 0)
}

/// Routes a deck action.
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::CreateDeck => {
            open_create(state);
        }
        UiAction::FocusDeckSearch => {
            tx.focus("decks-search", true);
        }
        UiAction::NextDeck => {
            let current = state.selected;
            let next =
                state.decks.iter().enumerate().find_map(|(index, deck)| {
                    if Some(deck.id) != current
                        && due_total(
                            state
                                .decks_ui
                                .stats
                                .get(index)
                                .copied()
                                .unwrap_or_default(),
                        ) > 0
                    {
                        Some(deck.id)
                    } else {
                        None
                    }
                });
            if let Some(id) = next {
                state.selected = Some(id);
                state.persist_ui();
            }
        }
        UiAction::Reload => {
            state.reload_collection();
            refresh(state);
        }
        _ => {}
    }
}
