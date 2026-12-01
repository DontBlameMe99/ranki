//! Browse actions: deck folding, row selection, the card menu, and removal.

use ranki_model::Id;
use rune::{Key, KeyEvent, PointerPress, Tx};

use crate::app::{
    SetAside, State as AppState, ToastKind, UiAction, View, dispatch,
    note_collection_change, set_aside_for_key,
};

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

/// Suspends or buries the focused card while the page holds the keyboard.
pub(super) fn shortcut_keys(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.confirmation.is_some() || state.help_open {
        return false;
    }
    let Some(action) = set_aside_for_key(state, event) else {
        return false;
    };
    dispatch(state, action, tx);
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
        UiAction::SetAside(set_aside_action) if state.view == View::Browse => {
            set_aside(state, set_aside_action);
        }
        _ => {}
    }
}

/// Suspends or buries the focused card and refreshes the table around it.
fn set_aside(state: &mut AppState, action: SetAside) {
    let Some(id) = state.browse.selected.primary() else {
        return;
    };
    let Some(card) = state.store.card(id).ok().flatten() else {
        state.toast(ToastKind::Error, "Could not read the selected card");
        return;
    };
    let written = match action {
        SetAside::Suspend => state.store.suspend_card(&card),
        SetAside::Bury => state.store.bury_card(&card),
    };
    if let Err(error) = written {
        state.toast(
            ToastKind::Error,
            format!("Could not {} card: {error}", action.verb()),
        );
        return;
    }
    note_collection_change(state);
    state.statistics.mark_stale();
    state.decks_ui.mark_stale();
    state.browse.mark_stale();
    let message = match action {
        SetAside::Suspend => String::from("Card suspended"),
        SetAside::Bury => String::from("Card buried"),
    };
    state.toast(ToastKind::Success, message);
}

/// Moves the table selection by `step` card rows, skipping group rows.
fn move_selection(state: &mut AppState, step: isize, tx: &mut Tx) {
    let cards = visible_cards(state);
    if cards.is_empty() {
        return;
    }
    let selected = cards
        .iter()
        .position(|id| Some(*id) == state.browse.selected.primary());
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
        state.browse.selected.select(*id);
        let _ = ensure_card_loaded(state, *id);
        tx.scroll_into_view_in("browse-rows", format!("browse-row-{id}"));
    }
}

/// The card ids of the table lines, in the order they appear on screen.
fn visible_cards(state: &AppState) -> Vec<Id> {
    state
        .browse
        .entries
        .iter()
        .filter_map(|entry| match entry {
            BrowseEntry::Card { row } => {
                state.browse.hits.get(*row).map(|hit| hit.card_id)
            }
            BrowseEntry::Group(_) => None,
        })
        .collect()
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

pub(super) fn select_card(state: &mut AppState, id: Id, tx: &Tx) {
    let order = visible_cards(state);
    state.browse.selected.click(id, &order, tx.mods());
    let _ = ensure_card_loaded(state, id);
    if let Some(anchor) = state.browse.selected.primary() {
        let _ = ensure_card_loaded(state, anchor);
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
    if !state.browse.selected.contains(id) {
        state.browse.selected.select(id);
    }
    state.browse.menu = Some(CardMenu {
        id,
        note_id,
        front,
        ids: state.browse.selected.ids().to_vec(),
        at,
    });
}

/// Removes cards, reloads the collection, and reports the result.
pub fn remove_cards(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    if ids.is_empty() {
        return;
    }
    let mut removed = 0_usize;
    let mut failure = None;
    for id in ids {
        match state.store.remove_card(*id) {
            Ok(()) => {
                removed = removed.saturating_add(1);
                let _ = state.browse.rows.remove(id);
            }
            Err(error) => failure = Some(error),
        }
    }
    if removed > 0 {
        state.browse.selected.clear();
        state.browse.menu = None;
        state.reload_collection();
        refresh(state);
        let message = if removed == 1 {
            String::from("Card removed")
        } else {
            format!("Removed {removed} cards")
        };
        state.toast(ToastKind::Success, message);
    }
    if let Some(error) = failure {
        state
            .toast(ToastKind::Error, format!("Could not remove card: {error}"));
    }
}
