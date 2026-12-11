//! Deck actions: create, rename, remove, fold, study, and action routing.

use std::collections::HashSet;

use ranki_model::Id;
use ranki_motion::animations;
use rune::{PointerPress, TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, UiAction};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::tree::due_total;

pub(super) fn open_create(state: &mut AppState) {
    state.decks_ui.create_open = true;
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
}

/// Opens the deck menu for `id`. A pointer press anchors it at that point
/// (`lit` false). The three-dot button passes the press point it got, or
/// nothing, and `lit` true, so the button holds its open shade.
pub fn open_menu(
    state: &mut AppState,
    id: Id,
    at: Option<PointerPress>,
    lit: bool,
) {
    state.decks_ui.menu = Some(super::MenuState { id, at, lit });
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
    for (index, _) in name.match_indices("::") {
        if let Some(prefix) = name.get(..index) {
            let _ = state.expanded.insert(prefix.to_owned());
        }
    }
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
    state.decks_ui.create_open = false;
    queue_write(state, move |store| match store.create_deck(&name) {
        Ok(deck) => Outcome {
            select_deck: Some(deck.id),
            after: AfterWrite::Decks,
            toast: Some((ToastKind::Success, String::from("Deck created"))),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("create deck"),
            after: AfterWrite::Decks,
            ..Outcome::default()
        },
    });
    state.persist_ui();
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
    // The store renames the whole subtree, so the cached rows follow it.
    if let Some(old_name) = &old {
        let prefix = format!("{old_name}::");
        for deck in &mut state.decks {
            if deck.name == *old_name {
                deck.name.clone_from(&name);
            } else if let Some(rest) = deck.name.strip_prefix(&prefix) {
                deck.name = format!("{name}::{rest}");
            }
        }
        rename_expanded_paths(state, old_name, &name);
    }
    state.decks_ui.rename = None;
    queue_write(state, move |store| match store.rename_deck(id, &name) {
        Ok(_) => Outcome {
            after: AfterWrite::Decks,
            toast: Some((ToastKind::Success, String::from("Deck renamed"))),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("rename deck"),
            after: AfterWrite::Decks,
            ..Outcome::default()
        },
    });
    state.persist_ui();
}

fn rename_expanded_paths(state: &mut AppState, old: &str, new: &str) {
    if old == new {
        return;
    }
    let prefix = format!("{old}::");
    // The deck table and the browse table fold on separate sets. A rename
    // from either screen carries both, so neither collapses the deck it
    // just renamed.
    for expanded in [&mut state.expanded, &mut state.browse.expanded] {
        let mut renamed = HashSet::with_capacity(expanded.len());
        for path in expanded.drain() {
            if path == old {
                let _ = renamed.insert(new.to_owned());
            } else if let Some(rest) = path.strip_prefix(&prefix) {
                let _ = renamed.insert(format!("{new}::{rest}"));
            } else {
                let _ = renamed.insert(path);
            }
        }
        *expanded = renamed;
    }
}

/// Removes a deck after its confirmation and refreshes the screen.
pub fn remove_deck(state: &mut AppState, id: Id, _tx: &mut Tx) {
    state.confirmation = None;
    // The store removes the whole subtree, so its rows leave together.
    let removed = state
        .decks
        .iter()
        .find(|deck| deck.id == id)
        .map(|deck| deck.name.clone());
    state.decks.retain(|deck| {
        removed.as_ref().is_none_or(|name| {
            deck.name != *name && !deck.name.starts_with(&format!("{name}::"))
        }) && deck.id != id
    });
    if state.selected == Some(id) {
        state.selected = None;
    }
    queue_write(state, move |store| match store.remove_deck(id) {
        Ok(()) => Outcome {
            after: AfterWrite::Decks,
            toast: Some((ToastKind::Success, String::from("Deck removed"))),
            ..Outcome::default()
        },
        Err(error) => Outcome {
            error: Some(error),
            failed: Some("remove deck"),
            after: AfterWrite::Decks,
            ..Outcome::default()
        },
    });
    state.persist_ui();
}

pub(super) fn toggle_deck(state: &mut AppState, path: String, tx: &mut Tx) {
    let opening = !state.expanded.remove(&path);
    if opening {
        let _ = state.expanded.insert(path);
    }
    state.decks_ui.menu = None;
    state.decks_ui.reflow();
    state.persist_ui();
    tx.motion(animations().fold.layout);
}

pub(super) fn study(state: &mut AppState, id: Option<Id>, tx: &mut Tx) {
    state.decks_ui.menu = None;
    // The store holds one session slot. Release the Add Card form's session
    // first, or the goto into Review releases it under the new study session.
    crate::add_card::end_session(state);
    crate::review::start(state, id, tx);
}

/// Routes a deck action.
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::CreateDeck => {
            open_create(state);
        }
        UiAction::Space => {
            if crate::review::space_settled(state) {
                study(state, None, tx);
            }
        }
        UiAction::StartStudy => study(state, None, tx),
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
        _ => {}
    }
}
