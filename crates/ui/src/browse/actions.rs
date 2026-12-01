//! Browse actions: deck folding, row selection, and the card writes the
//! selection bar and the card menu share.

use std::time::{SystemTime, UNIX_EPOCH};

use ranki_model::{Card, CardQueue, Id};
use rune::{Key, KeyEvent, PointerPress, Tx};

use crate::app::{
    Confirmation, SetAside, State as AppState, ToastKind, UiAction, View,
    dispatch, set_aside_for_key,
};
use crate::review;

use super::{
    CardMenu,
    collapse::COLLAPSE_MOTION,
    data::{BrowseEntry, ensure_card_loaded, load_visible_rows},
    query::{rebuild_browse_entries, refresh_browse, schedule_refresh},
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

/// Suspends or buries the selected cards, so the shortcut and the menu share
/// one write.
fn set_aside(state: &mut AppState, action: SetAside) {
    let ids = state.browse.selected.ids().to_vec();
    if ids.is_empty() {
        return;
    }
    match action {
        SetAside::Suspend => suspend_cards(state, &ids, true),
        SetAside::Bury => bury_cards(state, &ids, true),
    }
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
pub(super) fn visible_cards(state: &AppState) -> Vec<Id> {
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

/// Toggles one card from its checkbox.
pub(super) fn toggle_card(state: &mut AppState, id: Id) {
    state.browse.selected.toggle(id);
    if let Some(anchor) = state.browse.selected.primary() {
        let _ = ensure_card_loaded(state, anchor);
    }
}

/// Selects every card the query found, or clears the selection when they all
/// are. Cards of a collapsed deck are selected too, which is what the count in
/// the bar reports.
pub(super) fn select_all(state: &mut AppState) {
    let matched = hit_cards(state);
    if state.browse.selected.covers(&matched) {
        state.browse.selected.clear();
        return;
    }
    state.browse.selected.select_all(&matched);
    if let Some(id) = state.browse.selected.primary() {
        let _ = ensure_card_loaded(state, id);
    }
}

/// The card ids the query returned, whatever the deck tree shows.
pub(super) fn hit_cards(state: &AppState) -> Vec<Id> {
    state.browse.hits.iter().map(|hit| hit.card_id).collect()
}

/// Where a menu opened from `tx` should sit.
pub(super) fn press_point(state: &AppState, tx: &Tx) -> PointerPress {
    tx.press_point().map_or(
        PointerPress {
            x: state.width - 200.0,
            y: 120.0,
        },
        |press| PointerPress {
            x: press.window_x,
            y: press.window_y,
        },
    )
}

pub(super) fn open_card_menu(state: &mut AppState, id: Id, at: PointerPress) {
    if state.browse.menu.as_ref().is_some_and(|menu| menu.id == id) {
        state.browse.menu = None;
        return;
    }
    if !state.browse.selected.contains(id) {
        state.browse.selected.select(id);
    }
    open_selection_menu(state, at);
}

/// Opens the action menu for the current selection, anchored at `at`.
pub(super) fn open_selection_menu(state: &mut AppState, at: PointerPress) {
    let Some(id) = state.browse.selected.primary() else {
        return;
    };
    let Some(row) = state.browse.rows.get(&id) else {
        return;
    };
    let full = &row.preview;
    let mut front = full.chars().take(157).collect::<String>();
    if full.chars().count() > 157 {
        front.push_str("...");
    }
    state.browse.menu = Some(CardMenu {
        id,
        note_id: row.note.id,
        front,
        ids: state.browse.selected.ids().to_vec(),
        at,
    });
}

/// Moves the cards to `deck_id`, restoring a filtered card's home first the
/// way the CLI's `card move` does.
pub(super) fn move_cards(state: &mut AppState, ids: &[Id], deck_id: Id) {
    let mut written = Vec::new();
    let mut failure = None;
    for mut card in load_cards(state, ids) {
        if card.deck_id == deck_id && card.original_deck_id == 0 {
            continue;
        }
        let id = card.id;
        restore_home(&mut card);
        card.deck_id = deck_id;
        card.original_deck_id = 0;
        match state.store.update_card(&card, now_secs()) {
            Ok(()) => written.push(id),
            Err(error) => failure = Some(error),
        }
    }
    let moved = written.len();
    finish(state, &written, failure);
    report(state, moved, ("moved", "move"));
}

/// Suspends the cards, or restores them when they are suspended.
pub(super) fn suspend_cards(state: &mut AppState, ids: &[Id], suspend: bool) {
    let mut written = Vec::new();
    let mut failure = None;
    for mut card in load_cards(state, ids) {
        if (card.queue == CardQueue::Suspended) == suspend {
            continue;
        }
        let id = card.id;
        card.queue = if suspend {
            CardQueue::Suspended
        } else {
            CardQueue::from_code(ranki_storage::restore_queue(
                card.card_type,
                card.due,
            ))
        };
        match state.store.update_card(&card, now_secs()) {
            Ok(()) => written.push(id),
            Err(error) => failure = Some(error),
        }
    }
    let changed = written.len();
    let (done, verb) = if suspend {
        ("suspended", "suspend")
    } else {
        ("unsuspended", "unsuspend")
    };
    finish(state, &written, failure);
    report(state, changed, (done, verb));
}

/// Buries the cards for the rest of the day, or brings them back.
pub(super) fn bury_cards(state: &mut AppState, ids: &[Id], bury: bool) {
    let candidates = load_cards(state, ids)
        .into_iter()
        .filter(|card| bury != is_buried(card.queue))
        .map(|card| card.id)
        .collect::<Vec<_>>();
    let (done, verb) = if bury {
        ("buried", "bury")
    } else {
        ("unburied", "unbury")
    };
    if candidates.is_empty() {
        finish(state, &[], None);
        report(state, 0, (done, verb));
        return;
    }
    let result = if bury {
        state.store.bury_cards(&candidates)
    } else {
        state.store.unbury_cards(&candidates)
    };
    match result {
        Ok(changed) => {
            finish(state, &candidates, None);
            report(state, changed, (done, verb));
        }
        Err(error) => finish(state, &[], Some(error)),
    }
}

/// True for the two queues a manual bury moves a card out of.
const fn is_buried(queue: CardQueue) -> bool {
    matches!(queue, CardQueue::Buried | CardQueue::ManuallyBuried)
}

/// Adds and removes tags on the notes behind the cards, like Anki.
#[expect(
    clippy::too_many_arguments,
    reason = "a tag write names the selection and both tag lists"
)]
pub(super) fn edit_tags(
    state: &mut AppState,
    ids: &[Id],
    add: &[String],
    remove: &[String],
) {
    let notes = note_ids(state, ids);
    match state.store.edit_note_tags(&notes, add, remove) {
        Ok(0) => {
            finish(state, &[], None);
            state.toast(ToastKind::Warning, String::from("No tags changed"));
        }
        Ok(changed) => {
            finish(state, &[], None);
            let noun = if changed == 1 { "note" } else { "notes" };
            state.toast(
                ToastKind::Success,
                format!("Tags saved on {changed} {noun}"),
            );
        }
        Err(error) => finish(state, &[], Some(error)),
    }
}

/// Removes cards, reloads the collection, and reports the result.
pub fn remove_cards(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    if ids.is_empty() {
        return;
    }
    let mut gone = Vec::new();
    let mut failure = None;
    for id in ids {
        match state.store.remove_card(*id) {
            Ok(()) => {
                gone.push(*id);
                let _ = state.browse.rows.remove(id);
            }
            Err(error) => failure = Some(error),
        }
    }
    let removed = gone.len();
    if removed > 0 {
        state.browse.selected.clear();
        state.browse.menu = None;
        review::forget_cards(state, &gone);
        state.reload_collection();
        refresh_browse(state);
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

/// Asks for confirmation before the selection is deleted.
pub(super) fn confirm_remove(state: &mut AppState) {
    let ids = state.browse.selected.ids().to_vec();
    if ids.is_empty() {
        return;
    }
    let front = state
        .browse
        .selected
        .primary()
        .and_then(|id| state.browse.rows.get(&id))
        .map(|row| row.preview.clone())
        .unwrap_or_default();
    state.browse.menu = None;
    state.confirmation = Some(Confirmation::RemoveCards { ids, front });
}

/// The cards behind `ids`, read from the store so a card scrolled out of the
/// table is written too.
fn load_cards(state: &AppState, ids: &[Id]) -> Vec<Card> {
    let mut cards = Vec::with_capacity(ids.len());
    for id in ids {
        if let Ok(Some(card)) = state.store.card(*id) {
            cards.push(card);
        }
    }
    cards
}

/// The distinct notes behind `ids`, which is what a tag edit writes.
fn note_ids(state: &AppState, ids: &[Id]) -> Vec<Id> {
    let mut notes = Vec::new();
    for card in load_cards(state, ids) {
        if !notes.contains(&card.note_id) {
            notes.push(card.note_id);
        }
    }
    notes
}

/// Restores a card that lives in a filtered deck to its home deck's queue.
fn restore_home(card: &mut Card) {
    if card.original_deck_id == 0 {
        return;
    }
    if card.original_due != 0 {
        card.due = card.original_due;
    }
    card.original_due = 0;
    if card.queue == CardQueue::Preview {
        card.queue = CardQueue::from_code(ranki_storage::restore_queue(
            card.card_type,
            card.due,
        ));
    }
}

/// Reloads the collection and the table after a write, and reports a failure.
///
/// `written` is the cards the write changed: only those leave the session, so a
/// tag edit, a no-op and a failed write keep the queue as it was.
fn finish(
    state: &mut AppState,
    written: &[Id],
    failure: Option<ranki_model::StoreError>,
) {
    review::forget_cards(state, written);
    state.browse.menu = None;
    state.browse.prompt = None;
    state.reload_collection();
    refresh_browse(state);
    if let Some(error) = failure {
        state.toast(
            ToastKind::Error,
            format!("Could not save the change: {error}"),
        );
    }
}

/// Reports one bulk write with the count it changed.
fn report(state: &mut AppState, changed: usize, verbs: (&str, &str)) {
    let (done, verb) = verbs;
    if changed == 0 {
        state.toast(ToastKind::Warning, format!("Nothing to {verb}"));
        return;
    }
    let message = if changed == 1 {
        format!("1 card {done}")
    } else {
        format!("{changed} cards {done}")
    };
    state.toast(ToastKind::Success, message);
}

fn now_secs() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    i64::try_from(secs).unwrap_or(0)
}
