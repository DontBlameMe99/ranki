use crate::fold;
use std::collections::HashSet;
use std::sync::Arc;

use ranki_model::Id;
use ranki_motion::animations;
use rune::{Key, KeyEvent, PointerPress, TextEdit, Tx};

use crate::app::{State as AppState, ToastKind, UiAction, View};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::state::State;
use super::tree::{DeckRow, build_rows, due_total};

pub(super) const SUB_ROW_HEIGHT: f32 = 56.0;

pub(super) fn open_create(state: &mut AppState) {
    state.decks_ui.create_open = true;
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
}

impl AppState {
    pub const fn open_menu(&mut self, id: Id, at: Option<PointerPress>) {
        self.decks_ui.menu = Some(super::MenuState { id, at, lit: false });
    }

    pub const fn open_lit_menu(&mut self, id: Id, at: Option<PointerPress>) {
        self.decks_ui.menu = Some(super::MenuState { id, at, lit: true });
    }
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
        let rename = RenameDeck {
            old: old_name,
            new: &name,
            prefix: &prefix,
        };
        for deck in &mut state.decks {
            rename_deck(deck, &rename);
        }
        rename_expanded_paths(state, old_name, &name);
        if let Some(cursor) = &mut state.decks_ui.cursor {
            rename_cursor(cursor, old_name, &name);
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

struct RenameDeck<'a> {
    old: &'a str,
    new: &'a str,
    prefix: &'a str,
}

fn rename_deck(deck: &mut ranki_model::Deck, rename: &RenameDeck<'_>) {
    let RenameDeck { old, new, prefix } = *rename;
    if deck.name == old {
        deck.name.clear();
        deck.name.push_str(new);
        return;
    }
    if let Some(rest) = deck.name.strip_prefix(prefix) {
        deck.name = format!("{new}::{rest}");
    }
}

fn rename_cursor(cursor: &mut String, old: &str, new: &str) {
    if *cursor == old {
        cursor.clear();
        cursor.push_str(new);
        return;
    }
    if let Some(rest) = cursor.strip_prefix(&format!("{old}::")) {
        *cursor = format!("{new}::{rest}");
    }
}

fn rename_path(path: String, rename: &RenameDeck<'_>) -> String {
    if path == rename.old {
        return rename.new.to_owned();
    }
    if let Some(rest) = path.strip_prefix(rename.prefix) {
        return format!("{}::{rest}", rename.new);
    }
    path
}

fn rename_expanded_paths(state: &mut AppState, old: &str, new: &str) {
    if old == new {
        return;
    }
    let prefix = format!("{old}::");
    let rename = RenameDeck {
        old,
        new,
        prefix: &prefix,
    };
    let mut renamed = HashSet::with_capacity(state.expanded.len());
    for path in state.expanded.drain() {
        let _ = renamed.insert(rename_path(path, &rename));
    }
    state.expanded = renamed;
    state.rename_browse_expanded(old, new);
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
    state.set_fold(path, opening);
    tx.motion(animations().fold.layout);
}

impl AppState {
    fn set_fold(&mut self, path: String, opening: bool) {
        if opening {
            let _ = self.expanded.insert(path);
        } else {
            let _ = self.expanded.remove(&path);
        }
        self.decks_ui.menu = None;
        self.decks_ui.reflow();
        clamp_cursor(self);
        self.persist_ui();
    }
}

pub const fn navigation_blocked(state: &AppState) -> bool {
    state.confirmation.is_some()
        || state.help_open()
        || state.nav_more_open()
        || state.deck_options.deck.is_some()
        || state.exam_open()
        || state.filtered_deck.is_open()
        || state.study_ahead_open()
        || state.decks_ui.menu.is_some()
        || state.decks_ui.create_open
        || state.decks_ui.rename.is_some()
        || state.decks_ui.csv.is_some()
        || state.decks_ui.export.is_some()
        || state.decks_ui.import.is_some()
        || state.decks_ui.search.focused
}

fn sync_rows(state: &AppState) {
    state.ui_decks_actions_sync_rows();
}

fn clamp_cursor(state: &mut AppState) {
    state.ui_decks_actions_clamp_cursor();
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
    if let Some(cursor_path) = path {
        set_cursor(state, cursor_path, tx);
    }
}

fn fold_plan(
    rows: &[DeckRow],
    index: usize,
    opening: bool,
) -> Option<FoldPlan> {
    let row = rows.get(index)?;
    if opening {
        if row.fold.has_children() && !row.fold.is_expanded() {
            return Some(FoldPlan::Fold(true));
        }
        return rows
            .get(index.saturating_add(1))
            .filter(|child| child.depth > row.depth)
            .map(|child| FoldPlan::Cursor(child.path.clone()));
    }
    if row.fold.has_children() && row.fold.is_expanded() {
        return Some(FoldPlan::Fold(false));
    }
    row.path
        .rsplit_once("::")
        .and_then(|(parent, _)| {
            rows.iter().find(|candidate| candidate.path == parent)
        })
        .map(|parent| FoldPlan::Cursor(parent.path.clone()))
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
    let pending = {
        let rows = state.decks_ui.rows.borrow();
        let position = cursor_position(state, &rows);
        position.and_then(|index| fold_plan(&rows, index, opening))
    };
    let Some(plan) = pending else {
        return;
    };
    match plan {
        FoldPlan::Fold(open) => {
            let Some(path) = state.decks_ui.cursor.clone() else {
                return;
            };
            state.set_fold(path, open);
            tx.motion(animations().fold.layout);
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
    if matches!(&event.key, Key::Up) {
        move_cursor(state, false, tx);
    } else if matches!(&event.key, Key::Down) {
        move_cursor(state, true, tx);
    } else if matches!(&event.key, Key::Left) {
        fold_cursor(state, false, tx);
    } else if matches!(&event.key, Key::Right) {
        fold_cursor(state, true, tx);
    } else {
        return false;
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
    state.end_add_session();
    state.review_start(id, tx);
}

pub fn handle(state: &mut AppState, action: &UiAction, tx: &mut Tx) {
    if action == &UiAction::CreateDeck {
        open_create(state);
    } else if action == &UiAction::Space {
        if state.review_space_settled() && !study_cursor(state, tx) {
            study(state, None, tx);
        }
    } else if action == &UiAction::StudySelectedDeck {
        let _ = study_cursor(state, tx);
    } else if action == &UiAction::StartStudy {
        study(state, None, tx);
    } else if action == &UiAction::NextDeck {
        let current = state.selected;
        let next = state.decks.iter().enumerate().find_map(|(index, deck)| {
            let deck_stats =
                state.decks_ui.stats.get(index).copied().unwrap_or_default();
            (Some(deck.id) != current && due_total(deck_stats) > 0)
                .then_some(deck.id)
        });
        if let Some(id) = next {
            state.selected = Some(id);
            state.persist_ui();
        }
    }
}

impl AppState {
    fn ui_decks_actions_clamp_cursor(&mut self) {
        sync_rows(self);
        let present = {
            let rows = self.decks_ui.rows.borrow();
            self.decks_ui
                .cursor
                .as_deref()
                .is_some_and(|cursor| rows.iter().any(|row| row.path == cursor))
        };
        if self.decks_ui.cursor.is_some() && !present {
            self.decks_ui.cursor = None;
        }
    }

    pub(super) fn ui_decks_actions_sync_rows(&self) {
        self.ui_decks_view_sync_rows(&self.decks_ui);
    }

    pub(super) fn ui_decks_view_sync_rows(&self, ui: &State) {
        if !ui.dirty.get() {
            return;
        }
        let query = self.decks_ui.search.text.trim().to_lowercase();
        let signature = self.decks_rows_signature(ui, &query);
        if ui.row_signature.get() == Some(signature) {
            ui.dirty.set(false);
            return;
        }
        let rows = self.ui_decks_view_visible_rows(ui, &query);
        *ui.offsets.borrow_mut() = Arc::from(fold::offsets(
            rows.iter().map(|row| (row.path.as_str(), true)),
            SUB_ROW_HEIGHT,
        ));
        *ui.rows.borrow_mut() = rows;
        ui.row_signature.set(Some(signature));
        ui.dirty.set(false);
    }

    fn decks_rows_signature(&self, ui: &State, query_lower: &str) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::Hash as _;
        use std::hash::Hasher as _;
        let mut hasher = DefaultHasher::new();
        self.decks.len().hash(&mut hasher);
        for deck in &self.decks {
            deck.id.hash(&mut hasher);
            deck.name.hash(&mut hasher);
        }
        ui.stats.len().hash(&mut hasher);
        for stats in &ui.stats {
            stats.new_cards.hash(&mut hasher);
            stats.learning_cards.hash(&mut hasher);
            stats.review_cards.hash(&mut hasher);
            stats.total_cards.hash(&mut hasher);
        }
        query_lower.hash(&mut hasher);
        self.expanded.len().hash(&mut hasher);
        let mut expanded = 0_u64;
        for path in &self.expanded {
            let mut path_hash = DefaultHasher::new();
            path.hash(&mut path_hash);
            expanded ^= path_hash.finish();
        }
        expanded.hash(&mut hasher);
        hasher.finish()
    }
    fn ui_decks_view_visible_rows(
        &self,
        ui: &State,
        query_lower: &str,
    ) -> Vec<DeckRow> {
        let decks = &self.decks;
        let deck_stats = &ui.stats;
        let expanded = &self.expanded;
        if query_lower.is_empty() {
            return build_rows(decks, deck_stats, expanded);
        }
        let mut search_expanded = decks
            .iter()
            .map(|deck| deck.name.clone())
            .collect::<HashSet<_>>();
        for deck in decks {
            add_expanded_prefixes(&deck.name, &mut search_expanded);
        }
        let rows = build_rows(decks, deck_stats, &search_expanded);
        let mut keep = HashSet::new();
        for row in rows
            .iter()
            .filter(|row| row.path.to_lowercase().contains(query_lower))
        {
            let _ = keep.insert(row.path.as_str());
            insert_prefixes(&row.path, &mut keep);
        }
        rows.iter()
            .filter(|row| keep.contains(row.path.as_str()))
            .cloned()
            .collect()
    }
}

fn add_expanded_prefixes(name: &str, expanded: &mut HashSet<String>) {
    expanded.extend(
        name.match_indices("::")
            .filter_map(|(index, _)| name.get(..index))
            .map(ToOwned::to_owned),
    );
}

fn insert_prefixes<'a>(name: &'a str, keep: &mut HashSet<&'a str>) {
    keep.extend(
        name.match_indices("::")
            .filter_map(|(index, _)| name.get(..index)),
    );
}
