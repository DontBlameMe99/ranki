use std::collections::HashSet;

use ranki_model::Id;
use ranki_motion::animations;
use rune::{Key, KeyEvent, PointerPress, TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, UiAction, View};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::tree::{DeckRow, due_total};

pub(super) fn open_create(state: &mut AppState) {
    state.decks_ui.create_open = true;
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
}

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
            after: AfterWrite::Decks,
            ..Outcome::failed(error, "create deck")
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
        if let Some(cursor) = &mut state.decks_ui.cursor {
            if *cursor == *old_name {
                cursor.clone_from(&name);
            } else if let Some(rest) = cursor
                .strip_prefix(&format!("{old_name}::"))
                .map(ToOwned::to_owned)
            {
                *cursor = format!("{name}::{rest}");
            }
        }
    }
    state.decks_ui.rename = None;
    queue_write(state, move |store| match store.rename_deck(id, &name) {
        Ok(_) => Outcome {
            after: AfterWrite::Decks,
            ..Outcome::toast(ToastKind::Success, String::from("Deck renamed"))
        },
        Err(error) => Outcome {
            after: AfterWrite::Decks,
            ..Outcome::failed(error, "rename deck")
        },
    });
    state.persist_ui();
}

fn rename_expanded_paths(state: &mut AppState, old: &str, new: &str) {
    if old == new {
        return;
    }
    let prefix = format!("{old}::");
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

pub fn remove_deck(state: &mut AppState, id: Id, _tx: &mut Tx) {
    state.confirmation = None;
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
    if let Some(name) = &removed
        && state.decks_ui.cursor.as_deref().is_some_and(|cursor| {
            cursor == name || cursor.starts_with(&format!("{name}::"))
        })
    {
        state.decks_ui.cursor = None;
    }
    // Refresh now so the row and the summary drop the deck without
    // waiting for the write thread. A failed write reloads and restores.
    super::refresh(state);
    queue_write(state, move |store| match store.remove_deck(id) {
        Ok(()) => Outcome {
            reshaped: true,
            after: AfterWrite::Decks,
            ..Outcome::toast(ToastKind::Success, String::from("Deck removed"))
        },
        Err(error) => Outcome {
            after: AfterWrite::Decks,
            ..Outcome::failed(error, "remove deck")
        },
    });
    state.persist_ui();
}

pub(super) fn toggle_deck(state: &mut AppState, path: String, tx: &mut Tx) {
    let opening = !state.expanded.contains(&path);
    set_fold(state, path, opening, tx);
}

fn set_fold(state: &mut AppState, path: String, opening: bool, tx: &mut Tx) {
    if opening {
        let _ = state.expanded.insert(path);
    } else {
        let _ = state.expanded.remove(&path);
    }
    state.decks_ui.menu = None;
    state.decks_ui.reflow();
    clamp_cursor(state);
    state.persist_ui();
    tx.motion(animations().fold.layout);
}

pub fn navigation_blocked(state: &AppState) -> bool {
    state.confirmation.is_some()
        || state.help_open
        || state.nav.more_open
        || state.deck_options.deck.is_some()
        || state.exam.deck.is_some()
        || state.filtered_deck.is_open()
        || state.study_ahead.is_open()
        || state.decks_ui.menu.is_some()
        || state.decks_ui.create_open
        || state.decks_ui.rename.is_some()
        || state.decks_ui.csv.is_some()
        || state.decks_ui.export.is_some()
        || state.decks_ui.import.is_some()
        || state.decks_ui.search.focused
}

fn sync_rows(state: &AppState) {
    state.decks_ui.sync_rows(state);
}

fn clamp_cursor(state: &mut AppState) {
    sync_rows(state);
    let present = {
        let rows = state.decks_ui.rows.borrow();
        state
            .decks_ui
            .cursor
            .as_deref()
            .is_some_and(|cursor| rows.iter().any(|row| row.path == cursor))
    };
    if state.decks_ui.cursor.is_some() && !present {
        state.decks_ui.cursor = None;
    }
}

pub(super) fn on_search_change(state: &mut AppState) {
    state.decks_ui.replace();
    clamp_cursor(state);
}

fn cursor_position(state: &AppState, rows: &[DeckRow]) -> Option<usize> {
    let cursor = state.decks_ui.cursor.as_deref()?;
    rows.iter().position(|row| row.path == cursor)
}

fn scroll_cursor_into_view(path: &str, tx: &mut Tx) {
    tx.scroll_into_view_in("decks-rows", format!("deck-row-{path}"));
}

fn set_cursor(state: &mut AppState, path: String, tx: &mut Tx) {
    scroll_cursor_into_view(&path, tx);
    state.decks_ui.cursor = Some(path);
}

fn move_cursor(state: &mut AppState, down: bool, tx: &mut Tx) {
    clamp_cursor(state);
    let path = {
        let rows = state.decks_ui.rows.borrow();
        let last = rows.len().saturating_sub(1);
        let next = match cursor_position(state, &rows) {
            Some(position) if down => position.saturating_add(1).min(last),
            Some(position) => position.saturating_sub(1),
            None if down => 0,
            None => last,
        };
        rows.get(next).map(|row| row.path.clone())
    };
    if let Some(path) = path {
        set_cursor(state, path, tx);
    }
}

enum FoldPlan {
    Fold(bool),
    Cursor(String),
}

fn fold_cursor(state: &mut AppState, opening: bool, tx: &mut Tx) {
    if !state.decks_ui.search.text.trim().is_empty() {
        return;
    }
    clamp_cursor(state);
    let plan = {
        let rows = state.decks_ui.rows.borrow();
        let position = cursor_position(state, &rows);
        position
            .and_then(|position| rows.get(position).map(|row| (position, row)))
            .and_then(|(position, row)| {
                if opening {
                    if row.has_children && !row.expanded {
                        Some(FoldPlan::Fold(true))
                    } else {
                        rows.get(position.saturating_add(1))
                            .filter(|child| child.depth > row.depth)
                            .map(|child| FoldPlan::Cursor(child.path.clone()))
                    }
                } else if row.has_children && row.expanded {
                    Some(FoldPlan::Fold(false))
                } else {
                    row.path
                        .rsplit_once("::")
                        .map(|(parent, _)| parent)
                        .and_then(|parent| {
                            rows.iter()
                                .find(|candidate| candidate.path == parent)
                        })
                        .map(|parent| FoldPlan::Cursor(parent.path.clone()))
                }
            })
    };
    let Some(plan) = plan else {
        return;
    };
    match plan {
        FoldPlan::Fold(open) => {
            let Some(path) = state.decks_ui.cursor.clone() else {
                return;
            };
            set_fold(state, path, open, tx);
        }
        FoldPlan::Cursor(path) => set_cursor(state, path, tx),
    }
}

pub fn navigation_keys(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.view != View::Decks
        || navigation_blocked(state)
        || event.mods.cmd
        || event.mods.ctrl
        || event.mods.alt
    {
        return false;
    }
    match event.key {
        Key::Up => move_cursor(state, false, tx),
        Key::Down => move_cursor(state, true, tx),
        Key::Left => fold_cursor(state, false, tx),
        Key::Right => fold_cursor(state, true, tx),
        _ => return false,
    }
    tx.blur();
    true
}

fn study_cursor(state: &mut AppState, tx: &mut Tx) -> bool {
    clamp_cursor(state);
    let found = {
        let rows = state.decks_ui.rows.borrow();
        cursor_position(state, &rows)
            .map(|position| rows.get(position).and_then(|row| row.id))
    };
    match found {
        None => false,
        Some(Some(id)) => {
            study(state, Some(id), tx);
            true
        }
        Some(None) => true,
    }
}

pub(super) fn study(state: &mut AppState, id: Option<Id>, tx: &mut Tx) {
    state.decks_ui.menu = None;
    crate::add_card::end_session(state);
    crate::review::start(state, id, tx);
}

pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::CreateDeck => {
            open_create(state);
        }
        UiAction::Space => {
            if crate::review::space_settled(state) && !study_cursor(state, tx) {
                study(state, None, tx);
            }
        }
        UiAction::StudySelectedDeck => {
            let _ = study_cursor(state, tx);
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
