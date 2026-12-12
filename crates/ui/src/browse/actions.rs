//! Browse actions: deck folding, row selection, and the card writes the
//! shortcuts and the card menu share.
//!
//! A write that covers many cards runs on the worker: the screen shows the
//! change at once, and a failure is reported when it arrives.

use std::collections::HashSet;
use std::mem::take;
use std::path::Path;

use ranki_model::{
    Card, CardQueue, Id, Note, NoteModel, Rating, RemovedCards, Store,
    StoreError,
};
use ranki_motion::animations;
use rune::{Key, KeyEvent, PointerPress, Tx};

use crate::app::{
    Confirmation, SetAside, State as AppState, ToastKind, UiAction, View,
    dispatch, note_collection_change, now_secs, set_aside_for_key,
};
use crate::{add_card, decks, note_types, review, tags, theme};

use super::{
    CardMenu, UndoEntry,
    data::{BrowseEntry, LEECH_TAG, ensure_card_loaded, load_visible_rows},
    query::{rebuild_browse_entries, refresh_browse, schedule_refresh},
    writes::{AfterWrite, FailedGrade, Outcome, UndoBack},
};

/// Keeps Up and Down selecting cards on the Browse page.
pub fn navigation_keys(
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
        UiAction::Undo if state.view == View::Browse => undo(state),
        _ => {}
    }
}

/// Suspends or buries the selected cards, so the shortcut and the menu share
/// one write.
fn set_aside(state: &mut AppState, action: SetAside) {
    let ids = state.browse.selection.items().to_vec();
    if ids.is_empty() {
        return;
    }
    match action {
        SetAside::Suspend => suspend_cards(state, &ids, true),
        SetAside::Bury => bury_cards(state, &ids, true),
    }
}

/// Reverses the last write this screen made.
fn undo(state: &mut AppState) {
    if state.browse.queue.pending() > 0 {
        // The entry on record describes the write before the one still owed,
        // so there is nothing safe to reverse until that one reports.
        return;
    }
    let Some(entry) = state.browse.undo.take() else {
        return;
    };
    state.browse.menu = None;
    match entry {
        UndoEntry::Cards { before, session } => {
            queue_write(state, move |store| {
                restore_cards(store, &before, session)
            });
        }
        UndoEntry::Tags { before } => {
            queue_write(state, move |store| restore_tags(store, &before));
        }
        UndoEntry::Removed {
            removed,
            session,
            pruned,
        } => {
            queue_write(state, move |store| {
                restore_removed(store, &removed, session, &pruned)
            });
        }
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
        .position(|id| state.browse.selection.primary() == Some(id));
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
        // The sound belonged to the preview the table leaves behind.
        if state.browse.selection.primary() != Some(id) {
            state.sound.stop();
        }
        state.browse.selecting = false;
        state.browse.selection.select(*id);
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

fn nearest_visible(
    before: &[Id],
    now_visible: &[Id],
    selected: Id,
) -> Option<Id> {
    let pos = before.iter().position(|id| *id == selected)?;
    let earlier = before.get(..pos).and_then(|head| {
        head.iter()
            .rev()
            .find(|id| now_visible.contains(id))
            .copied()
    });
    let later = pos
        .checked_add(1)
        .and_then(|start| before.get(start..))
        .and_then(|rest| rest.iter().find(|id| now_visible.contains(id)))
        .copied();
    earlier.or(later).or_else(|| now_visible.first().copied())
}

/// Moves the selection off a card a collapse just hid, onto the nearest
/// still-visible card. The detail panel and the write shortcuts act on
/// the selected card, and arrow keys would jump to the table ends.
fn rescue_hidden_selection(state: &mut AppState, before: &[Id], selected: Id) {
    let now_visible = visible_cards(state);
    if now_visible.contains(&selected) {
        return;
    }
    if let Some(id) = nearest_visible(before, &now_visible, selected) {
        state.browse.selecting = false;
        state.browse.selection.select(id);
        let _ = ensure_card_loaded(state, id);
    }
}
pub(super) fn toggle_group(state: &mut AppState, path: &str, tx: &mut Tx) {
    let before = visible_cards(state);
    let primary = state.browse.selection.primary().copied();
    let opening = !state.browse.expanded.remove(path);
    if opening {
        let _ = state.browse.expanded.insert(path.to_owned());
    }
    rebuild_browse_entries(state);
    let visible = state.browse.visible.clone();
    let _ = load_visible_rows(state, visible);
    if !opening && let Some(selected) = primary {
        rescue_hidden_selection(state, &before, selected);
    }
    tx.motion(animations().fold.layout);
}

pub(super) fn select_card(state: &mut AppState, id: Id, tx: &Tx) {
    // The sound belonged to the preview that is being replaced.
    state.sound.stop();
    let order = visible_cards(state);
    state.browse.selection.click(id, &order, tx.mods());
    let _ = ensure_card_loaded(state, id);
    if let Some(anchor) = state.browse.selection.primary() {
        let _ = ensure_card_loaded(state, *anchor);
    }
}

/// A primary press on a card row. At a phone width a plain tap opens the
/// card's actions, with Edit first, instead of only filling the preview the
/// way a desktop click does. In touch selection mode a plain tap toggles the
/// card, so more cards can join the selection. A press with Shift, Ctrl, or
/// Cmd keeps the desktop click rules at any width, and any press outside
/// phone widths leaves touch selection mode.
pub(super) fn tap_card(state: &mut AppState, id: Id, tx: &Tx) {
    let mods = tx.mods();
    let modified = mods.shift || mods.cmd || mods.ctrl;
    if modified || !theme::is_mobile_width(state.width) {
        state.browse.selecting = false;
        state.browse.toggled_tap = false;
        select_card(state, id, tx);
        return;
    }
    if state.browse.selecting {
        state.browse.toggled_tap = true;
        toggle_card(state, id);
        return;
    }
    select_card(state, id, tx);
    let at = press_point(state, tx);
    open_card_menu(state, id, at);
}

/// A long press on a card row, which Rune turns into a secondary press after
/// holding a finger still for 0.5 seconds within its 8 point slop. At a phone
/// width it enters touch selection mode with this card in the selection:
/// long-pressing an already selected card keeps it and enters the mode, and
/// long-pressing while the mode holds toggles the card like a tap does.
pub(super) fn long_press_card(state: &mut AppState, id: Id) {
    // The sound belonged to the preview that is being replaced.
    state.sound.stop();
    if !state.browse.selecting && state.browse.selection.contains(&id) {
        state.browse.selecting = true;
        let _ = ensure_card_loaded(state, id);
        return;
    }
    toggle_card(state, id);
}

/// Toggles one card in the selection and keeps touch selection mode in step
/// with it: the mode holds exactly while the selection does.
fn toggle_card(state: &mut AppState, id: Id) {
    state.browse.selection.toggle(id);
    state.browse.selecting = !state.browse.selection.is_empty();
    let _ = ensure_card_loaded(state, id);
    if let Some(anchor) = state.browse.selection.primary() {
        let _ = ensure_card_loaded(state, *anchor);
    }
}

/// Opens the card's note in the edit form, as a double click and the card
/// menu's Edit item do.
#[expect(
    clippy::too_many_arguments,
    reason = "a card and its note are both named by the row and the menu"
)]
pub(super) fn edit_card(
    state: &mut AppState,
    id: Id,
    note_id: Id,
    tx: &mut Tx,
) {
    state.browse.menu = None;
    add_card::edit_note(state, id, note_id, tx);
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
    if !state.browse.selection.contains(&id) {
        state.browse.selecting = false;
        state.browse.selection.select(id);
    }
    open_selection_menu(state, id, at);
}
/// Opens the deck menu the decks screen draws, for the deck at `id`. The
/// card menu closes first, so the two never draw together. A right click
/// anchors at the press. The three-dot button passes the press point it
/// got, or nothing, with `lit` true.
#[expect(
    clippy::too_many_arguments,
    reason = "a menu open is its deck, anchor, and button shade"
)]
pub(super) fn open_deck_menu(
    state: &mut AppState,
    id: Id,
    at: Option<PointerPress>,
    lit: bool,
) {
    state.browse.menu = None;
    decks::open_menu(state, id, at, lit);
}

/// Opens the action menu for the current selection, anchored at `at`. The
/// menu describes card `id`, the one it opened on, while its actions act
/// on the whole selection.
pub(super) fn open_selection_menu(
    state: &mut AppState,
    id: Id,
    at: PointerPress,
) {
    let ids = state.browse.selection.items().to_vec();
    if !ids.contains(&id) || !state.browse.rows.contains_key(&id) {
        return;
    }
    let queues = selection_queues(state, &ids);
    let unbury = queues.is_some_and(|q| q.buried && !q.due);
    let unsuspend = queues.is_some_and(|q| q.suspended && !q.other);
    let Some(row) = state.browse.rows.get(&id) else {
        return;
    };
    let full = &row.preview;
    let mut front = full.chars().take(157).collect::<String>();
    if full.chars().count() > 157 {
        front.push_str("...");
    }
    state.decks_ui.menu = None;
    state.browse.menu = Some(CardMenu {
        id,
        note_id: row.note.id,
        front,
        unbury,
        unsuspend,
        ids,
        at,
    });
}

/// Which queue kinds the selection holds, for the bury and suspend
/// items. The clicked card never decides these, the way a bulk action
/// bar never takes the first row's value for a disagreeing selection.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent queue kind the selection holds"
)]
#[derive(Clone, Copy, Default)]
struct SelectionQueues {
    buried: bool,
    due: bool,
    suspended: bool,
    other: bool,
}

impl SelectionQueues {
    fn mark(&mut self, queue: CardQueue) {
        self.buried |= is_buried(queue);
        self.due |= queue.is_due();
        self.suspended |= queue == CardQueue::Suspended;
        self.other |= queue != CardQueue::Suspended;
    }

    /// Whether both items are settled on the forward verbs. A due card
    /// settles bury, and as a non-suspended card it settles suspend too.
    const fn settled(self) -> bool {
        self.due
    }
}

/// The queue kinds across `ids`, from cached rows first and then chunked
/// store reads for the rest, without loading full rows. Nothing when a
/// queue cannot be read, so both items fail safe to the forward action.
#[expect(
    clippy::excessive_nesting,
    reason = "the scan settles inside the cached loop and the chunk loop"
)]
fn selection_queues(state: &AppState, ids: &[Id]) -> Option<SelectionQueues> {
    let mut queues = SelectionQueues::default();
    let mut missing = Vec::new();
    for id in ids {
        match state.browse.rows.get(id) {
            Some(row) => queues.mark(row.queue),
            None => missing.push(*id),
        }
        if queues.settled() {
            return Some(queues);
        }
    }
    for chunk in missing.chunks(256) {
        let loaded = match state.store.cards_with_notes(chunk) {
            Ok(loaded) if loaded.len() == chunk.len() => loaded,
            _ => return None,
        };
        for (card, _) in loaded {
            queues.mark(card.queue);
            if queues.settled() {
                return Some(queues);
            }
        }
    }
    Some(queues)
}

/// Changes the note type of every note behind `ids`, carrying fields over by
/// position the way the edit form does.
///
/// A note the new type would leave without cards is skipped instead of losing
/// its cards, and the conversion reshapes the cards it keeps, so Ctrl Z has
/// nothing to put back. The study stage renders again when it draws one of
/// these notes.
pub(super) fn change_note_types(
    state: &mut AppState,
    ids: &[Id],
    model_id: Id,
) {
    let Some(model) = state
        .models
        .iter()
        .find(|model| model.id == model_id)
        .cloned()
    else {
        return;
    };
    show_note_type(state, ids, &model);
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        change_note_types_in(store, &targets, &model)
    });
}

/// Carries the notes behind `ids` to `model`, which is what the worker writes.
fn change_note_types_in(
    store: &mut dyn Store,
    ids: &[Id],
    model: &NoteModel,
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut seen = HashSet::new();
    let mut changed = 0_usize;
    let mut skipped = 0_usize;
    let loaded = match load_notes(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    for (_, note) in loaded {
        if !seen.insert(note.id) || note.model_id == model.id {
            continue;
        }
        let mut note = note;
        note.fields = carry_fields(&note.fields, model.fields.len());
        note.model_id = model.id;
        if model.card_ordinals(&note.fields).is_empty() {
            skipped = skipped.saturating_add(1);
            continue;
        }
        match store.update_note_type(&note) {
            Ok(removed) => {
                outcome.notes.push(note.id);
                changed = changed.saturating_add(1);
                outcome.cards.extend(removed);
            }
            Err(error) => {
                outcome.error = Some(error);
                break;
            }
        }
    }
    if changed > 0 {
        // The type change reshaped the cards, so an older entry no longer
        // describes what is on screen.
        outcome.reshaped = true;
    }
    if outcome.error.is_none() {
        outcome.toast = Some(changed_message(changed, skipped, &model.name));
    }
    outcome
}

/// What a type change tells the user once it lands.
fn changed_message(
    changed: usize,
    skipped: usize,
    model: &str,
) -> (ToastKind, String) {
    if changed == 0 {
        if skipped == 0 {
            return (ToastKind::Warning, String::from("Nothing to change"));
        }
        return (
            ToastKind::Warning,
            format!(
                "Nothing changed: {skipped} {} would make no cards",
                if skipped == 1 { "note" } else { "notes" }
            ),
        );
    }
    let noun = if changed == 1 { "note" } else { "notes" };
    let skipped_note = if skipped == 0 {
        String::new()
    } else {
        format!(", {skipped} skipped")
    };
    (
        ToastKind::Success,
        format!("{changed} {noun} changed to {model}{skipped_note}"),
    )
}

/// Shows the selection as `model` before the write lands.
fn show_note_type(state: &mut AppState, ids: &[Id], model: &NoteModel) {
    let picked = picked(ids);
    for (id, row) in &mut state.browse.rows {
        if !picked.contains(id) {
            continue;
        }
        row.note.fields = carry_fields(&row.note.fields, model.fields.len());
        row.note.model_id = model.id;
        row.model.clone_from(&model.name);
        row.occlusion = model.is_image_occlusion();
    }
}

/// Carries fields over by position, so a type with fewer fields drops the
/// text past the last one and a type with more leaves the new ones empty.
fn carry_fields(fields: &[String], count: usize) -> Vec<String> {
    (0..count)
        .map(|index| fields.get(index).cloned().unwrap_or_default())
        .collect()
}

/// Moves the cards to `deck_id`, restoring a filtered card's home first the
/// way the CLI's `card move` does.
pub(super) fn move_cards(state: &mut AppState, ids: &[Id], deck_id: Id) {
    let Some(name) = state
        .decks
        .iter()
        .find(|deck| deck.id == deck_id)
        .map(|deck| deck.name.clone())
    else {
        return;
    };
    show_deck(state, ids, &name);
    let targets = ids.to_vec();
    queue_write(state, move |store| move_cards_in(store, &targets, deck_id));
}

/// Moves the cards behind `ids` to `deck_id`, which is what the worker writes.
fn move_cards_in(store: &mut dyn Store, ids: &[Id], deck_id: Id) -> Outcome {
    let mut outcome = Outcome::default();
    let loaded = match load_cards(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    for card in loaded {
        if card.deck_id == deck_id && card.original_deck_id == 0 {
            continue;
        }
        let mut moved = card.clone();
        restore_home(&mut moved);
        moved.deck_id = deck_id;
        moved.original_deck_id = 0;
        match store.update_card(&moved, now_secs()) {
            Ok(()) => {
                outcome.cards.push(moved.id);
                outcome.before.push(card);
            }
            Err(error) => {
                outcome.error = Some(error);
                break;
            }
        }
    }
    outcome.toast = Some(count_message(outcome.cards.len(), "moved", "move"));
    outcome
}

/// Shows the selection in `deck` before the write lands.
fn show_deck(state: &mut AppState, ids: &[Id], deck: &str) {
    let picked = picked(ids);
    for hit in &mut state.browse.hits {
        if picked.contains(&hit.card_id) {
            deck.clone_into(&mut hit.deck_path);
        }
    }
    for (id, row) in &mut state.browse.rows {
        if picked.contains(id) {
            deck.clone_into(&mut row.deck);
        }
    }
    rebuild_browse_entries(state);
}

/// Suspends the cards, or restores them when they are suspended.
pub(super) fn suspend_cards(state: &mut AppState, ids: &[Id], suspend: bool) {
    show_suspended(state, ids, suspend);
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        suspend_cards_in(store, &targets, suspend)
    });
}

/// Shows the suspend or unsuspend on the rows already on screen, so a
/// menu reopened before the write lands offers the new contrary action,
/// as `show_buried` does for bury.
fn show_suspended(state: &mut AppState, ids: &[Id], suspend: bool) {
    let picked = picked(ids);
    for (id, row) in &mut state.browse.rows {
        if !picked.contains(id) {
            continue;
        }
        row.queue = match (suspend, row.queue == CardQueue::Suspended) {
            (true, false) => CardQueue::Suspended,
            (false, true) => CardQueue::from_code(
                ranki_storage::restore_queue(row.card_type, row.due_raw),
            ),
            (_, _) => row.queue,
        };
    }
}

/// Suspends or restores the cards behind `ids`, as the worker writes them.
fn suspend_cards_in(
    store: &mut dyn Store,
    ids: &[Id],
    suspend: bool,
) -> Outcome {
    let mut outcome = Outcome::default();
    let loaded = match load_cards(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    for card in loaded {
        if (card.queue == CardQueue::Suspended) == suspend {
            continue;
        }
        let mut changed = card.clone();
        changed.queue = if suspend {
            CardQueue::Suspended
        } else {
            CardQueue::from_code(ranki_storage::restore_queue(
                changed.card_type,
                changed.due,
            ))
        };
        match store.update_card(&changed, now_secs()) {
            Ok(()) => {
                outcome.cards.push(changed.id);
                outcome.before.push(card);
            }
            Err(error) => {
                outcome.error = Some(error);
                break;
            }
        }
    }
    let (done, verb) = if suspend {
        ("suspended", "suspend")
    } else {
        ("unsuspended", "unsuspend")
    };
    outcome.toast = Some(count_message(outcome.cards.len(), done, verb));
    outcome
}

/// Buries the cards for the rest of the day, or brings them back.
pub(super) fn bury_cards(state: &mut AppState, ids: &[Id], bury: bool) {
    show_buried(state, ids, bury);
    let targets = ids.to_vec();
    queue_write(state, move |store| bury_cards_in(store, &targets, bury));
}

/// Shows the bury or unbury on the rows already on screen, so a menu
/// reopened before the write lands offers the new contrary action.
fn show_buried(state: &mut AppState, ids: &[Id], bury: bool) {
    let picked = picked(ids);
    for (id, row) in &mut state.browse.rows {
        if !picked.contains(id) {
            continue;
        }
        row.queue = match (bury, row.queue.is_due(), is_buried(row.queue)) {
            (true, true, _) => CardQueue::ManuallyBuried,
            (false, _, true) => CardQueue::from_code(
                ranki_storage::restore_queue(row.card_type, row.due_raw),
            ),
            (_, _, _) => row.queue,
        };
    }
}

/// Buries or brings back the cards behind `ids`, as the worker writes them.
fn bury_cards_in(store: &mut dyn Store, ids: &[Id], bury: bool) -> Outcome {
    let mut outcome = Outcome::default();
    let mut candidates = Vec::new();
    let loaded = match load_cards(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    for card in loaded {
        let candidate = if bury {
            card.queue.is_due()
        } else {
            is_buried(card.queue)
        };
        if candidate {
            candidates.push(card.id);
            outcome.before.push(card);
        }
    }
    let (done, verb) = if bury {
        ("buried", "bury")
    } else {
        ("unburied", "unbury")
    };
    if candidates.is_empty() {
        outcome.toast = Some(count_message(0, done, verb));
        return outcome;
    }
    let result = if bury {
        store.bury_cards(&candidates)
    } else {
        store.unbury_cards(&candidates)
    };
    match result {
        Ok(changed) => {
            outcome.cards = candidates;
            outcome.toast = Some(count_message(changed, done, verb));
        }
        Err(error) => {
            // A failed call leaves nothing to put back.
            outcome.before.clear();
            outcome.error = Some(error);
        }
    }
    outcome
}

/// True for the two queues a manual bury moves a card out of.
const fn is_buried(queue: CardQueue) -> bool {
    matches!(queue, CardQueue::Buried | CardQueue::ManuallyBuried)
}

/// Forgets the cards: back to the new queue with scheduling cleared.
/// `reset_counts` also clears reps and lapses, which is the Reset Progress
/// the menu offers next to it. Undo restores the cards but keeps the manual
/// revlog rows the forget wrote, as history Anki also keeps.
pub(super) fn forget_cards(
    state: &mut AppState,
    ids: &[Id],
    reset_counts: bool,
) {
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        forget_cards_in(store, &targets, reset_counts)
    });
}

fn forget_cards_in(
    store: &mut dyn Store,
    ids: &[Id],
    reset_counts: bool,
) -> Outcome {
    let mut outcome = Outcome::default();
    let loaded = match load_cards(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    match store.forget_cards(ids, reset_counts) {
        Ok(changed) => {
            outcome.cards = loaded.iter().map(|card| card.id).collect();
            outcome.before = loaded;
            let (done, verb) = if reset_counts {
                ("reset", "reset")
            } else {
                ("forgot", "forget")
            };
            outcome.toast = Some(count_message(changed, done, verb));
        }
        Err(error) => {
            outcome.error = Some(error);
        }
    }
    outcome
}

/// Reschedules the cards to come due in `interval_days` days.
pub(super) fn reschedule_cards(
    state: &mut AppState,
    ids: &[Id],
    interval_days: i32,
) {
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        reschedule_cards_in(store, &targets, interval_days)
    });
}

fn reschedule_cards_in(
    store: &mut dyn Store,
    ids: &[Id],
    interval_days: i32,
) -> Outcome {
    let mut outcome = Outcome::default();
    let loaded = match load_cards(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    match store.reschedule_cards(ids, interval_days) {
        Ok(changed) => {
            outcome.cards = loaded.iter().map(|card| card.id).collect();
            outcome.before = loaded;
            outcome.toast =
                Some(count_message(changed, "rescheduled", "reschedule"));
        }
        Err(error) => {
            outcome.error = Some(error);
        }
    }
    outcome
}

/// Sets the cards due on `target`, turning them into review cards. The
/// day number is worked out on the worker from its own timing, so the
/// prompt only carries the calendar date.
pub(super) fn set_due_cards(
    state: &mut AppState,
    ids: &[Id],
    target: chrono::NaiveDate,
) {
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        set_due_cards_in(store, &targets, target)
    });
}

fn set_due_cards_in(
    store: &mut dyn Store,
    ids: &[Id],
    target: chrono::NaiveDate,
) -> Outcome {
    let mut outcome = Outcome::default();
    let loaded = match load_cards(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    let store_now = now_secs();
    let timing = match store.timing(store_now) {
        Ok(timing) => timing,
        Err(error) => return failed(error),
    };
    let offset = match store.local_utc_offset(store_now) {
        Ok(offset) => offset,
        Err(error) => return failed(error),
    };
    let due_day = ranki_storage::due_day_for_date(&timing, offset, target);
    match store.set_due_cards(ids, due_day) {
        Ok(changed) => {
            outcome.cards = loaded.iter().map(|card| card.id).collect();
            outcome.before = loaded;
            outcome.toast = Some(count_message(
                changed,
                "rescheduled",
                "set a due date for",
            ));
        }
        Err(error) => {
            outcome.error = Some(error);
        }
    }
    outcome
}

/// Sorts the table by `sort`, reversing the order when that column is
/// already the sort. Hits on screen carry every sort key, so no new search
/// runs.
pub(super) fn set_sort(state: &mut AppState, sort: super::BrowseSort) {
    if state.browse.sort == sort {
        state.browse.sort_descending = !state.browse.sort_descending;
    } else {
        state.browse.sort = sort;
        state.browse.sort_descending = false;
    }
    super::data::sort_hits(
        &mut state.browse.hits,
        state.browse.sort,
        state.browse.sort_descending,
    );
    rebuild_browse_entries(state);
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
    show_tags(state, ids, add, remove);
    let targets = ids.to_vec();
    let added = add.to_vec();
    let removed = remove.to_vec();
    queue_write(state, move |store| {
        edit_tags_in(store, &targets, &added, &removed)
    });
}

/// Writes the tag change onto the notes behind `ids`.
#[expect(
    clippy::too_many_arguments,
    reason = "a tag write names the selection and both tag lists"
)]
fn edit_tags_in(
    store: &mut dyn Store,
    ids: &[Id],
    add: &[String],
    remove: &[String],
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut notes = Vec::new();
    let mut seen = HashSet::new();
    let loaded = match load_notes(store, ids) {
        Ok(loaded) => loaded,
        Err(error) => return failed(error),
    };
    for (_, note) in loaded {
        if seen.insert(note.id) {
            notes.push(note.id);
            outcome.tags.push((note.id, note.tags));
        }
    }
    match store.edit_note_tags(&notes, add, remove) {
        Ok(0) => {
            outcome.tags.clear();
            outcome.toast =
                Some((ToastKind::Warning, String::from("No tags changed")));
        }
        Ok(changed) => {
            let noun = if changed == 1 { "note" } else { "notes" };
            outcome.toast = Some((
                ToastKind::Success,
                format!("Tags saved on {changed} {noun}"),
            ));
        }
        Err(error) => {
            // A failed write leaves nothing to put back.
            outcome.tags.clear();
            outcome.error = Some(error);
        }
    }
    outcome
}

/// Adds the tags `tags` does not carry yet.
fn add_missing(tags: &mut Vec<String>, wanted: &[String]) {
    for tag in wanted {
        if !has_tag(tags, tag) {
            tags.push(tag.clone());
        }
    }
}

/// Shows the tag write on the rows already on screen.
#[expect(
    clippy::too_many_arguments,
    reason = "a tag write names the selection and both tag lists"
)]
fn show_tags(
    state: &mut AppState,
    ids: &[Id],
    add: &[String],
    remove: &[String],
) {
    let picked = picked(ids);
    for (id, row) in &mut state.browse.rows {
        if !picked.contains(id) {
            continue;
        }
        add_missing(&mut row.note.tags, add);
        row.note.tags.retain(|tag| !has_tag(remove, tag));
        row.tags = row
            .note
            .tags
            .iter()
            .filter(|tag| !tag.trim().is_empty())
            .cloned()
            .collect();
        row.leech = row
            .note
            .tags
            .iter()
            .any(|tag| tag.trim().eq_ignore_ascii_case(LEECH_TAG));
    }
}

/// Removes cards, and drops them from the table at once.
///
/// The images and sounds the removed notes named go with them once nothing
/// else names them, so a removal here also takes the media off the device and,
/// on the next sync, off `AnkiWeb`.
pub fn remove_cards(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    if ids.is_empty() {
        return;
    }
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    show_removed(state, ids);
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        // The rows in the table are virtualized, so the store is the only
        // complete record of what the removed notes said.
        let fields = removed_note_fields(store, &targets);
        let mut outcome = remove_cards_in(store, &targets);
        outcome.pruned = prune_media(&collection, &media_dir, &fields);
        outcome
    });
}

/// The fields of the notes behind `ids`, read before their rows go.
fn removed_note_fields(store: &dyn Store, ids: &[Id]) -> Vec<String> {
    let mut fields = Vec::new();
    let mut notes = HashSet::new();
    for id in ids {
        let Ok(Some(card)) = store.card(*id) else {
            continue;
        };
        if !notes.insert(card.note_id) {
            continue;
        }
        if let Ok(Some(note)) = store.note(card.note_id) {
            fields.extend(note.fields);
        }
    }
    fields
}

/// Removes the media the deleted notes named and nothing names any more.
///
/// The files wait in `media.trash`, so an undone removal puts them back. The
/// delete already landed, so a cleanup failure is reported on stderr rather
/// than as a failed removal.
fn prune_media(
    collection: &Path,
    media_dir: &Path,
    fields: &[String],
) -> Vec<ranki_format::PrunedMedia> {
    if fields.is_empty() {
        return Vec::new();
    }
    match ranki_format::remove_unused_media(collection, media_dir, fields) {
        Ok(removed) => {
            if !removed.is_empty() {
                eprintln!(
                    "ranki: media: removed {} unused {}",
                    removed.len(),
                    if removed.len() == 1 { "file" } else { "files" }
                );
            }
            removed
        }
        Err(error) => {
            eprintln!("ranki: media: {error}");
            Vec::new()
        }
    }
}

/// Removes the cards behind `ids`, which is what the worker writes.
fn remove_cards_in(store: &mut dyn Store, ids: &[Id]) -> Outcome {
    let mut outcome = Outcome::default();
    match store.remove_cards(ids) {
        Ok(removed) => {
            let count = removed.cards.len();
            outcome.cards = removed.cards.iter().map(|card| card.id).collect();
            outcome.removed = Some(removed);
            let message = if count == 1 {
                String::from("Card removed")
            } else {
                format!("Removed {count} cards")
            };
            outcome.toast = Some((ToastKind::Success, message));
        }
        Err(error) => outcome.error = Some(error),
    }
    outcome
}

/// Drops the removed cards from the table before the write lands.
fn show_removed(state: &mut AppState, ids: &[Id]) {
    let picked = picked(ids);
    state
        .browse
        .hits
        .retain(|hit| !picked.contains(&hit.card_id));
    state.browse.rows.retain(|id, _| !picked.contains(id));
    state.browse.selection.clear();
    state.browse.selecting = false;
    state.browse.menu = None;
    rebuild_browse_entries(state);
}

/// Hands a write to the worker, or runs it here when the window keeps writes
/// on its own thread. Every screen queues through here, so writes stay in
/// the order the user asked for them on one connection. Returns the deck a
/// finished inline write gathered for study, if it gathered one.
pub fn queue_write<F>(state: &mut AppState, job: F) -> Option<(Id, u64)>
where
    F: FnOnce(&mut dyn Store) -> Outcome + Send + 'static,
{
    let outcome = state
        .browse
        .queue
        .submit(&mut *state.store, Box::new(job))?;
    let study = outcome.study;
    let kind = outcome.after;
    finish_write(state, outcome);
    refresh_writes(state, kind);
    study
}

/// Applies what a finished write reports: the rows it leaves in the session,
/// the undo entry, and the message it owes the user.
pub(super) fn finish_write(state: &mut AppState, outcome: Outcome) {
    let Outcome {
        cards,
        restored,
        notes,
        before,
        tags,
        removed: removed_set,
        pruned,
        reshaped,
        log,
        select_deck,
        select_model,
        model_from,
        study: _,
        saved,
        saved_draft,
        reschedule,
        undo_back,
        grade_failed,
        undo_landed,
        error: failure,
        failed,
        after: _,
        retry,
        toast,
    } = outcome;
    let session = review::forget_cards(state, &cards, removed_set.is_some());
    review::restore_cards(state, &restored);
    review::reload_stage_for(state, &notes);
    if reshaped {
        state.browse.undo = None;
    } else if let Some(removed) = removed_set {
        state.browse.undo = Some(UndoEntry::Removed {
            removed,
            session,
            pruned,
        });
    } else if !tags.is_empty() {
        state.browse.undo = Some(UndoEntry::Tags { before: tags });
    } else if !before.is_empty() {
        state.browse.undo = Some(UndoEntry::Cards { before, session });
    }
    if let Some((failed_before, failed_session)) = retry {
        state.browse.undo = Some(UndoEntry::Cards {
            before: failed_before,
            session: failed_session,
        });
    }
    // A grade shows its card as graded before its log exists. The undo entry
    // it pushed carries no log yet, so the first one waiting takes this log.
    finish_grade_log(state, log);
    // The fixups run while the outcome still says how the write ended. A
    // failure stands alone in its toast below.
    let save_failed =
        failure.is_some() || matches!(toast, Some((ToastKind::Error, _)));
    apply_report(
        state,
        select_deck,
        select_model,
        model_from.as_ref(),
        saved,
        saved_draft.as_ref(),
        reschedule,
        undo_back,
        grade_failed.as_ref(),
        undo_landed,
        save_failed,
    );
    if let Some(error) = failure {
        // The error toast stands alone instead of hiding behind a result.
        state.toast(
            ToastKind::Error,
            format!(
                "Could not {}: {error}",
                failed.unwrap_or("save the change")
            ),
        );
        return;
    }
    if let Some((kind, text)) = toast {
        state.toast(kind, text);
    }
}

/// Reads back what a reported write changed. A session write already shows
/// its result on stage, so only the stamp and the stale marks move. The
/// rest reload the cached decks and models, then the screen the write
/// belongs to, so the window shows what landed instead of what it expected.
pub(super) fn refresh_writes(state: &mut AppState, kind: AfterWrite) {
    if kind == AfterWrite::Session {
        note_collection_change(state);
        state.statistics.mark_stale();
        state.decks_ui.mark_stale();
        return;
    }
    // A prompt the user opened for the next action stays open through the
    // reload, so a landing write never closes it mid-typing.
    let prompt = state.browse.prompt.take();
    state.reload_collection();
    state.browse.prompt = prompt;
    // A write still owed keeps its change on screen until it reports, so
    // this refresh is owed too. It drains when the queue empties, instead
    // of being lost because a later poll only sees the newest write.
    if state.browse.queue.pending() > 0 {
        if !state.browse.refresh_owed.contains(&kind) {
            state.browse.refresh_owed.push(kind);
        }
        return;
    }
    refresh_kind(state, kind);
    let owed = take(&mut state.browse.refresh_owed);
    for owed_kind in owed {
        refresh_kind(state, owed_kind);
    }
}

/// Re-reads the screen one kind of write belongs to.
fn refresh_kind(state: &mut AppState, kind: AfterWrite) {
    match kind {
        AfterWrite::Collection => {
            if state.view == View::Browse {
                refresh_browse(state);
            }
        }
        AfterWrite::Decks => decks::refresh(state),
        AfterWrite::Tags => tags::refresh(state),
        AfterWrite::NoteTypes => note_types::refresh_after_write(state),
        AfterWrite::Session => {}
    }
}

/// What a worker reports when it could not read the cards it was asked about.
fn failed(error: StoreError) -> Outcome {
    Outcome {
        error: Some(error),
        ..Outcome::default()
    }
}

/// The cards behind `ids`, read in one call so the worker never opens the
/// collection per card.
fn load_cards(store: &dyn Store, ids: &[Id]) -> Result<Vec<Card>, StoreError> {
    store
        .cards_with_notes(ids)
        .map(|loaded| loaded.into_iter().map(|(card, _)| card).collect())
}

/// The cards behind `ids` with their notes, which is what a tag or type write
/// reads.
type LoadedNotes = Vec<(Card, Note)>;

fn load_notes(
    store: &dyn Store,
    ids: &[Id],
) -> Result<LoadedNotes, StoreError> {
    store.cards_with_notes(ids)
}

/// `ids` as a membership test for the rows on screen.
fn picked(ids: &[Id]) -> HashSet<Id> {
    ids.iter().copied().collect()
}

/// Puts every card back, and returns the ones that landed to the session.
fn restore_cards(
    store: &mut dyn Store,
    before: &[Card],
    session: Vec<Card>,
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut restored = Vec::new();
    for card in before {
        match restore_card(store, card) {
            Ok(()) => restored.push(card.id),
            Err(error) => {
                outcome.error.get_or_insert(error);
            }
        }
    }
    let succeeded: HashSet<Id> = restored.iter().copied().collect();
    let failed_before: Vec<Card> = before
        .iter()
        .filter(|card| !succeeded.contains(&card.id))
        .cloned()
        .collect();
    let (succeeded_session, failed_session): (Vec<Card>, Vec<Card>) = session
        .into_iter()
        .partition(|card| succeeded.contains(&card.id));
    outcome.restored = succeeded_session;
    if !failed_before.is_empty() {
        outcome.retry = Some((failed_before, failed_session));
    }
    outcome
}

/// Puts a card back the way `before` describes, keeping the stamps it has now.
fn restore_card(
    store: &mut dyn Store,
    before: &Card,
) -> Result<(), StoreError> {
    let Some(mut card) = store.card(before.id)? else {
        return Err(StoreError::NotFound(format!("card {}", before.id)));
    };
    card.deck_id = before.deck_id;
    card.card_type = before.card_type;
    card.queue = before.queue;
    card.due = before.due;
    card.interval = before.interval;
    card.factor = before.factor;
    card.reps = before.reps;
    card.lapses = before.lapses;
    card.left = before.left;
    card.original_due = before.original_due;
    card.original_deck_id = before.original_deck_id;
    card.data.clone_from(&before.data);
    store.update_card(&card, now_secs())
}

/// Puts back every card, note, and log a removal deleted, and returns the
/// restored cards to the session.
#[expect(
    clippy::too_many_arguments,
    reason = "an undo needs the rows, the session, and the trashed media"
)]
fn restore_removed(
    store: &mut dyn Store,
    removed: &RemovedCards,
    session: Vec<Card>,
    pruned: &[ranki_format::PrunedMedia],
) -> Outcome {
    let mut outcome = Outcome::default();
    match store.restore_removed(removed) {
        Ok(()) => outcome.restored = session,
        Err(error) => outcome.error = Some(error),
    }
    if let Err(error) = ranki_format::restore_media(pruned) {
        eprintln!("ranki: media: {error}");
    }
    outcome
}

/// Puts each note's tags back, one write per distinct change.
fn restore_tags(
    store: &mut dyn Store,
    before: &[(Id, Vec<String>)],
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut groups: Vec<TagChange> = Vec::new();
    for (note_id, tags) in before {
        let note = match store.note(*note_id) {
            Ok(Some(note)) => note,
            Ok(None) => continue,
            Err(error) => {
                outcome.error = Some(error);
                return outcome;
            }
        };
        let change = TagChange {
            add: tags
                .iter()
                .filter(|tag| !has_tag(&note.tags, tag))
                .cloned()
                .collect(),
            remove: note
                .tags
                .iter()
                .filter(|tag| !has_tag(tags, tag))
                .cloned()
                .collect(),
            notes: vec![*note_id],
        };
        if change.is_empty() {
            continue;
        }
        match groups.iter_mut().find(|group| {
            group.add == change.add && group.remove == change.remove
        }) {
            Some(group) => group.notes.push(*note_id),
            None => groups.push(change),
        }
    }
    for group in groups {
        if let Err(error) =
            store.edit_note_tags(&group.notes, &group.add, &group.remove)
        {
            outcome.error = Some(error);
            return outcome;
        }
    }
    outcome
}

/// The tags one undo adds back and takes away, with the notes it does it to.
struct TagChange {
    add: Vec<String>,
    remove: Vec<String>,
    notes: Vec<Id>,
}

impl TagChange {
    const fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

/// Whether `tags` holds `wanted`, matching the store's case-blind comparison.
fn has_tag(tags: &[String], wanted: &str) -> bool {
    let key = wanted.to_lowercase();
    tags.iter().any(|tag| tag.to_lowercase() == key)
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

/// The message one bulk write reports, from the count it changed.
fn count_message(
    changed: usize,
    done: &str,
    verb: &str,
) -> (ToastKind, String) {
    if changed == 0 {
        return (ToastKind::Warning, format!("Nothing to {verb}"));
    }
    let message = if changed == 1 {
        format!("1 card {done}")
    } else {
        format!("{changed} cards {done}")
    };
    (ToastKind::Success, message)
}

/// Gives the first grade of `card_id` still waiting for its log that log.
fn patch_log(undo: &mut [review::UndoEntry], card_id: Id, log_id: Id) {
    for entry in undo {
        let review::UndoEntry::Grade {
            card, revlog_id, ..
        } = entry
        else {
            continue;
        };
        if card.id == card_id && *revlog_id == 0 {
            *revlog_id = log_id;
            return;
        }
    }
}

/// Gives a landed grade's log to its undo entry and releases the card's
/// in-flight guard.
fn finish_grade_log(state: &mut AppState, log: Option<(Id, Id)>) {
    let Some((card_id, log_id)) = log else {
        return;
    };
    patch_log(&mut state.review.undo, card_id, log_id);
    if state.review.grade_in_flight == Some(card_id) {
        state.review.grade_in_flight = None;
    }
}

/// Runs the fixups a reported write owes the window beyond its toast: a
/// reschedule prompt, the add form's reset or reopening, and a failed
/// review undo given back.
#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "one report carries each fixup it owes the window"
)]
fn apply_report(
    state: &mut AppState,
    select_deck: Option<Id>,
    select_model: Option<Id>,
    model_from: Option<&NoteModel>,
    saved: Option<Id>,
    saved_draft: Option<&add_card::SavedDraft>,
    reschedule: Option<Id>,
    undo_back: Option<UndoBack>,
    grade_failed: Option<&FailedGrade>,
    undo_landed: bool,
    save_failed: bool,
) {
    // A deck created before a study session started must not become that
    // session's deck when its report lands.
    if state.view != View::Review
        && let Some(id) = select_deck
    {
        state.selected = Some(id);
        state.add.deck_id = Some(id);
    }
    // A type created before the editor moved on must not become its draft.
    if let Some(id) = select_model
        && model_from
            == state
                .note_types
                .draft
                .as_ref()
                .map(note_types::Draft::model)
                .as_ref()
    {
        state.note_types.selection.select(id);
    }
    if !save_failed && let Some(deck) = reschedule {
        state.confirmation = Some(Confirmation::RescheduleDeck { deck });
    }
    // The form clears only when it still holds what was saved: text typed
    // or a note opened while the write was in flight keeps its place.
    if let Some(note_id) = saved {
        let untouched = match saved_draft {
            Some(snapshot) => state.add.matches_snapshot(snapshot),
            None => state.add.editing_note() == Some(note_id),
        };
        match (save_failed, untouched) {
            (true, _) if state.add.editing_note() == Some(note_id) => {
                state.view = View::AddCard;
            }
            (false, true) => add_card::reset_draft(state),
            (true, _) | (false, false) => {}
        }
    }
    if let Some(failed) = grade_failed {
        review::reconcile_failed_grade(state, failed);
    }
    if undo_landed {
        state.review.undo_in_flight = false;
    }
    if let Some(back) = undo_back {
        give_back_undo(state, back);
    }
}

/// Takes back a review undo whose write failed: the card it staged leaves
/// the stage again, its counters count once more, and its entry returns.
fn give_back_undo(state: &mut AppState, back: UndoBack) {
    let generation = match &back {
        UndoBack::Grade { generation, .. }
        | UndoBack::SetAside { generation, .. } => *generation,
    };
    if generation != state.review.generation {
        return;
    }
    state.review.undo_in_flight = false;
    match back {
        UndoBack::Grade {
            card,
            revlog_id,
            rating,
            spent,
            generation: _,
        } => {
            review::unstage(state, &card);
            state.review.answered = state.review.answered.saturating_add(1);
            if rating == Rating::Again {
                state.review.again_count =
                    state.review.again_count.saturating_add(1);
            }
            state.review.studied += spent;
            state.review.undo.push(review::UndoEntry::Grade {
                card,
                revlog_id,
                rating,
                spent,
            });
        }
        UndoBack::SetAside {
            card,
            spent,
            generation: _,
        } => {
            review::unstage(state, &card);
            state
                .review
                .undo
                .push(review::UndoEntry::SetAside { card, spent });
        }
    }
}
