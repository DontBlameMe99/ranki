//! Browse actions: deck folding, row selection, the card menu, and removal.

use ranki_model::Id;
use rune::{Key, KeyEvent, PointerPress, Tx};

use crate::app::{State as AppState, ToastKind, UiAction, View};

use super::{
    CardMenu,
    collapse::COLLAPSE_MOTION,
    data::{BrowseEntry, ensure_card_loaded, load_visible_rows},
    query::{rebuild_browse_entries, schedule_refresh},
    refresh,
};

/// Keeps Up and Down selecting cards while the search field has focus.
pub(super) fn navigation_keys(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.confirmation.is_some() || state.help_open {
        return false;
    }
    let action = if event.key == Key::Up {
        UiAction::BrowseUp
    } else if event.key == Key::Down {
        UiAction::BrowseDown
    } else {
        return false;
    };
    handle(state, action, tx);
    true
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::wildcard_enum_match_arm,
    reason = "the action contract takes ownership and ignores unrelated actions"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::ClearBrowseSearch => {
            state.browse.search.clear();
            schedule_refresh(state, tx);
            tx.focus("browse-search-input", true);
        }
        UiAction::BrowseUp | UiAction::BrowseDown
            if state.view == View::Browse =>
        {
            let step = if action == UiAction::BrowseUp { -1 } else { 1 };
            move_selection(state, step, tx);
        }
        _ => {}
    }
}

/// Moves the table selection by `step` card rows, skipping group rows.
fn move_selection(state: &mut AppState, step: isize, tx: &mut Tx) {
    let cards = state
        .browse
        .entries
        .iter()
        .filter_map(|entry| match entry {
            BrowseEntry::Card { row } => {
                state.browse.hits.get(*row).map(|hit| hit.card_id)
            }
            BrowseEntry::Group(_) => None,
        })
        .collect::<Vec<_>>();
    if cards.is_empty() {
        return;
    }
    let selected = cards
        .iter()
        .position(|id| Some(*id) == state.browse.selected);
    let last = cards.len().saturating_sub(1);
    let next = match selected {
        Some(position) if step < 0 => {
            position.saturating_sub(step.unsigned_abs())
        }
        Some(position) => {
            position.saturating_add(step.unsigned_abs()).min(last)
        }
        None if step < 0 => last,
        None => 0,
    };
    if let Some(id) = cards.get(next) {
        select_card(state, *id);
        tx.scroll_into_view_in("browse-rows", format!("browse-row-{id}"));
    }
}

pub(super) fn toggle_group(state: &mut AppState, path: &str, tx: &mut Tx) {
    if !state.browse.expanded.remove(path) {
        let _ = state.browse.expanded.insert(path.to_owned());
    }
    rebuild_browse_entries(state);
    let visible = state.browse.visible.clone();
    let _ = load_visible_rows(state, visible);
    tx.motion(COLLAPSE_MOTION);
}

pub(super) fn select_card(state: &mut AppState, id: Id) {
    if state.browse.selected != Some(id) {
        state.browse.selected = Some(id);
        let _ = ensure_card_loaded(state, id);
    }
}

pub(super) fn open_card_menu(state: &mut AppState, id: Id, at: PointerPress) {
    if state.browse.menu.as_ref().is_some_and(|menu| menu.id == id) {
        state.browse.menu = None;
        return;
    }
    let Some((note_id, front)) = state.browse.rows.get(&id).map(|row| {
        let full = &row.preview;
        let mut front = full.chars().take(157).collect::<String>();
        if full.chars().count() > 157 {
            front.push_str("...");
        }
        (row.note.id, front)
    }) else {
        return;
    };
    state.browse.selected = Some(id);
    state.browse.menu = Some(CardMenu {
        id,
        note_id,
        front,
        at,
    });
}

/// Removes a card, reloads the collection, and reports the result.
pub fn remove_card(state: &mut AppState, id: Id, _tx: &mut Tx) {
    match state.store.remove_card(id) {
        Ok(()) => {
            state.browse.selected = None;
            let _ = state.browse.rows.remove(&id);
            state.browse.menu = None;
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Card removed");
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove card: {error}"),
            );
        }
    }
}
