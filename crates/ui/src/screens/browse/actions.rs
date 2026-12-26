use std::collections::HashSet;
use std::mem::take;
use std::path::Path;

use ranki_core::Store;
use ranki_model::{Card, CardQueue, Id, Note, NoteModel, Rating, StoreError};
use ranki_motion::animations;
use rune::{Key, KeyEvent, PointerPress, Tx};

use crate::app::{
    Confirmation, SetAside, State as AppState, ToastKind, UiAction, View,
    dispatch, note_collection_change, now_secs, set_aside_for_key,
};
use crate::{add_card, decks, note_types, review, tags, theme};

use super::{
    BuryChoice, CardMenu, SuspendChoice, UndoEntry,
    data::{BrowseEntry, ensure_card_loaded, load_visible_rows},
    query::{rebuild_browse_entries, refresh_browse, schedule_refresh},
};
use crate::{AfterWrite, Outcome, UndoBack, queue_write};

pub fn navigation_keys(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.confirmation.is_some() || state.help_open() {
        return false;
    }
    let action = if event.key == Key::Up {
        UiAction::BrowseUp
    } else if event.key == Key::Down {
        UiAction::BrowseDown
    } else {
        return false;
    };
    handle(state, &action, tx);
    true
}

pub(super) fn shortcut_keys(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.confirmation.is_some() || state.help_open() {
        return false;
    }
    let Some(action) = set_aside_for_key(state, event) else {
        return false;
    };
    dispatch(state, &action, tx);
    true
}

pub fn handle(state: &mut AppState, action: &UiAction, tx: &mut Tx) {
    if action == &UiAction::ClearBrowseSearch {
        state.browse.search.clear();
        schedule_refresh(state, tx);
        tx.focus("browse-search", true);
    } else if matches!(action, UiAction::BrowseUp | UiAction::BrowseDown)
        && state.view == View::Browse
    {
        let step = if action == &UiAction::BrowseUp { -1 } else { 1 };
        move_selection(state, step, tx);
    } else if state.view == View::Browse
        && let UiAction::SetAside(set_aside_action) = &action
    {
        set_aside(state, *set_aside_action);
    } else if action == &UiAction::Undo && state.view == View::Browse {
        undo(state);
    }
}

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

fn undo(state: &mut AppState) {
    if state.browse.queue.pending() > 0 {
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
                let mut outcome = Outcome::default();
                match restore_removed_in(store, &removed) {
                    Ok(()) => outcome.restored = session,
                    Err(error) => outcome.error = Some(error),
                }
                restore_removed_media(&pruned);
                outcome
            });
        }
    }
}

fn restore_removed_in(
    store: &mut dyn Store,
    removed: &ranki_model::RemovedCards,
) -> Result<(), StoreError> {
    store.restore_removed(removed)
}

fn restore_removed_media(pruned: &[ranki_format::PrunedMedia]) {
    if let Err(error) = ranki_format::restore_media(pruned) {
        eprintln!("ranki: media: {error}");
    }
}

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
        if state.browse.selection.primary() != Some(id) {
            state.sound.stop();
        }
        state.browse.set_selecting(false);
        state.browse.selection.select(*id);
        let _ = ensure_card_loaded(state, *id);
        tx.scroll_into_view_in("browse-rows", format!("browse-row-{id}"));
    }
}

pub fn select_all(state: &mut AppState) -> bool {
    if state.browse.prompt.is_some() {
        return false;
    }
    let ids = state
        .browse
        .hits
        .iter()
        .map(|hit| hit.card_id)
        .collect::<Vec<_>>();
    state.browse.selection.select_all(&ids);
    state.browse.set_selecting(!ids.is_empty());
    if let Some(id) = state.browse.selection.primary() {
        let _ = ensure_card_loaded(state, *id);
    }
    true
}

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

fn rescue_hidden_selection(state: &mut AppState, before: &[Id], selected: Id) {
    let now_visible = visible_cards(state);
    if now_visible.contains(&selected) {
        return;
    }
    if let Some(id) = nearest_visible(before, &now_visible, selected) {
        state.browse.set_selecting(false);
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
    state.sound.stop();
    let order = visible_cards(state);
    let mods = tx.mods();
    if mods.shift {
        state.browse.selection.extend(id, &order);
    } else if mods.cmd || mods.ctrl {
        state.browse.selection.toggle(id);
    } else {
        state.browse.selection.select(id);
    }
    let _ = ensure_card_loaded(state, id);
    if let Some(anchor) = state.browse.selection.primary() {
        let _ = ensure_card_loaded(state, *anchor);
    }
}

pub(super) fn tap_card(state: &mut AppState, id: Id, tx: &Tx) {
    let mods = tx.mods();
    let modified = mods.shift || mods.cmd || mods.ctrl;
    if modified || !theme::is_mobile_width(state.width) {
        state.browse.set_selecting(false);
        state.browse.set_toggled_tap(false);
        select_card(state, id, tx);
        return;
    }
    if state.browse.selecting() {
        state.browse.set_toggled_tap(true);
        toggle_card(state, id);
        return;
    }
    select_card(state, id, tx);
    let at = press_point(state, tx);
    open_card_menu(state, id, at);
}

pub(super) fn long_press_card(state: &mut AppState, id: Id) {
    state.sound.stop();
    if !state.browse.selecting() && state.browse.selection.contains(&id) {
        state.browse.set_selecting(true);
        let _ = ensure_card_loaded(state, id);
        return;
    }
    toggle_card(state, id);
}

fn toggle_card(state: &mut AppState, id: Id) {
    state.browse.selection.toggle(id);
    state
        .browse
        .set_selecting(!state.browse.selection.is_empty());
    if let Some(anchor) = state.browse.selection.primary() {
        let _ = ensure_card_loaded(state, *anchor);
    }
}

impl AppState {
    pub(super) fn edit_card(&mut self, card_id: Id, note_id: Id) -> bool {
        self.browse.menu = None;
        self.edit_note(card_id, note_id)
    }
}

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
        state.browse.set_selecting(false);
        state.browse.selection.select(id);
    }
    open_selection_menu(state, id, at);
}
impl AppState {
    pub(super) fn open_deck_menu(&mut self, id: Id, at: Option<PointerPress>) {
        self.browse.menu = None;
        self.open_menu(id, at);
    }

    pub(super) fn open_lit_deck_menu(
        &mut self,
        id: Id,
        at: Option<PointerPress>,
    ) {
        self.browse.menu = None;
        self.open_lit_menu(id, at);
    }
}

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
    let unbury = queues.is_some_and(SelectionQueues::unbury);
    let unsuspend = queues.is_some_and(SelectionQueues::unsuspend);
    let Some(row) = state.browse.rows.get(&id) else {
        return;
    };
    let full = &row.question;
    let mut front = full.chars().take(157).collect::<String>();
    if full.chars().count() > 157 {
        front.push_str("...");
    }
    state.decks_ui.menu = None;
    state.browse.menu = Some(CardMenu {
        id,
        note_id: row.note.id,
        front,
        suspend: if unsuspend {
            SuspendChoice::Unsuspend
        } else {
            SuspendChoice::Suspend
        },
        bury: if unbury {
            BuryChoice::Unbury
        } else {
            BuryChoice::Bury
        },
        ids,
        at,
    });
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum UnburyOffer {
    #[default]
    None,
    Offered,
    DueSeen,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum UnsuspendOffer {
    #[default]
    None,
    Offered,
    Blocked,
}

#[derive(Clone, Copy, Default)]
struct SelectionQueues {
    unbury: UnburyOffer,
    unsuspend: UnsuspendOffer,
}

impl SelectionQueues {
    fn mark(&mut self, queue: CardQueue) {
        if queue.is_due() {
            self.unbury = UnburyOffer::DueSeen;
        } else if is_buried(queue) && self.unbury != UnburyOffer::DueSeen {
            self.unbury = UnburyOffer::Offered;
        }
        if queue == CardQueue::Suspended
            && self.unsuspend != UnsuspendOffer::Blocked
        {
            self.unsuspend = UnsuspendOffer::Offered;
        } else if queue != CardQueue::Suspended {
            self.unsuspend = UnsuspendOffer::Blocked;
        }
    }

    const fn settled(self) -> bool {
        matches!(self.unbury, UnburyOffer::DueSeen)
    }

    const fn unbury(self) -> bool {
        matches!(self.unbury, UnburyOffer::Offered)
    }

    const fn unsuspend(self) -> bool {
        matches!(self.unsuspend, UnsuspendOffer::Offered)
    }
}

fn mark_queue(
    queues: &mut SelectionQueues,
    queue: ranki_model::CardQueue,
) -> bool {
    queues.mark(queue);
    queues.settled()
}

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
        if loaded
            .iter()
            .any(|(card, _)| mark_queue(&mut queues, card.queue))
        {
            return Some(queues);
        }
    }
    Some(queues)
}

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
        outcome.reshaped = true;
    }
    if outcome.error.is_none() {
        outcome.toast = Some(changed_message(changed, skipped, &model.name));
    }
    outcome
}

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

fn carry_fields(fields: &[String], count: usize) -> Vec<String> {
    (0..count)
        .map(|index| fields.get(index).cloned().unwrap_or_default())
        .collect()
}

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
        moved.move_out_of_filtered_deck(deck_id);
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

pub(super) fn suspend_cards(state: &mut AppState, ids: &[Id], suspend: bool) {
    show_suspended(state, ids, suspend);
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        suspend_cards_in(store, &targets, suspend)
    });
}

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

pub(super) fn bury_cards(state: &mut AppState, ids: &[Id], bury: bool) {
    show_buried(state, ids, bury);
    let targets = ids.to_vec();
    queue_write(state, move |store| bury_cards_in(store, &targets, bury));
}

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
            outcome.before.clear();
            outcome.error = Some(error);
        }
    }
    outcome
}

const fn is_buried(queue: CardQueue) -> bool {
    matches!(queue, CardQueue::Buried | CardQueue::ManuallyBuried)
}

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
#[derive(Clone)]
pub(super) struct TagEdit {
    ids: Vec<Id>,
    add: Vec<String>,
    remove: Vec<String>,
}

impl TagEdit {
    pub(super) const fn new(
        ids: Vec<Id>,
        add: Vec<String>,
        remove: Vec<String>,
    ) -> Self {
        Self { ids, add, remove }
    }

    pub(super) fn apply(self, state: &mut AppState) {
        self.preview(state);
        queue_write(state, move |store| self.write(store));
    }

    fn preview(&self, state: &mut AppState) {
        let picked = picked(&self.ids);
        for (_, row) in state
            .browse
            .rows
            .iter_mut()
            .filter(|(id, _)| picked.contains(*id))
        {
            add_missing(&mut row.note.tags, &self.add);
            row.note.tags.retain(|tag| !has_tag(&self.remove, tag));
            row.tags = row
                .note
                .tags
                .iter()
                .filter(|tag| !tag.trim().is_empty())
                .cloned()
                .collect();
        }
    }

    fn write(&self, store: &mut dyn Store) -> Outcome {
        let mut outcome = Outcome::default();
        let mut notes = Vec::new();
        let mut seen = HashSet::new();
        let loaded = match load_notes(store, &self.ids) {
            Ok(loaded) => loaded,
            Err(error) => return failed(error),
        };
        for (_, note) in
            loaded.into_iter().filter(|(_, note)| seen.insert(note.id))
        {
            notes.push(note.id);
            outcome.tags.push((note.id, note.tags));
        }
        match self.apply_store(store, &notes) {
            Ok(0) => {
                outcome.tags.clear();
                outcome.toast =
                    Some((ToastKind::Warning, String::from("No tags changed")));
            }
            Ok(changed) => {
                outcome.toast = Some(tags_saved_toast(changed));
            }
            Err(error) => {
                outcome.tags.clear();
                outcome.error = Some(error);
            }
        }
        outcome
    }

    fn apply_store(
        &self,
        store: &mut dyn Store,
        notes: &[Id],
    ) -> Result<usize, StoreError> {
        let mut changed = 0;
        if !self.remove.is_empty() {
            changed = changed.max(store.edit_note_tags(
                notes,
                &ranki_model::TagEdit::removing(&self.remove),
            )?);
        }
        if !self.add.is_empty() {
            changed = changed.max(store.edit_note_tags(
                notes,
                &ranki_model::TagEdit::adding(&self.add),
            )?);
        }
        Ok(changed)
    }
}
fn tags_saved_toast(changed: usize) -> (ToastKind, String) {
    let noun = if changed == 1 { "note" } else { "notes" };
    (
        ToastKind::Success,
        format!("Tags saved on {changed} {noun}"),
    )
}

fn add_missing(tags: &mut Vec<String>, wanted: &[String]) {
    for tag in wanted {
        if !has_tag(tags, tag) {
            tags.push(tag.clone());
        }
    }
}

pub fn remove_cards(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    if ids.is_empty() {
        return;
    }
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    show_removed(state, ids);
    let targets = ids.to_vec();
    queue_write(state, move |store| {
        let fields = removed_note_fields(store, &targets);
        let mut outcome = remove_cards_in(store, &targets);
        outcome.pruned = prune_media(&collection, &media_dir, &fields);
        outcome
    });
}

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

fn show_removed(state: &mut AppState, ids: &[Id]) {
    let picked = picked(ids);
    state
        .browse
        .hits
        .retain(|hit| !picked.contains(&hit.card_id));
    state.browse.rows.retain(|id, _| !picked.contains(id));
    state.browse.selection.clear();
    state.browse.set_selecting(false);
    state.browse.menu = None;
    rebuild_browse_entries(state);
}

pub fn finish_write(state: &mut AppState, mut outcome: Outcome) {
    let session =
        review::forget_cards(state, &outcome.cards, outcome.removed.is_some());
    review::restore_cards(state, &outcome.restored);
    review::reload_stage_for(state, &outcome.notes);
    finish_grade_log(state, outcome.log);
    let save_failed = outcome.error.is_some()
        || matches!(outcome.toast, Some((ToastKind::Error, _)));
    apply_select_targets(state, &outcome);
    apply_reschedule(state, &outcome, save_failed);
    apply_saved_draft(state, &outcome, save_failed);
    if let Some(failed) = &outcome.grade_failed {
        review::reconcile_failed_grade(state, failed);
    }
    if outcome.undo_landed {
        state.review.set_undo_in_flight(false);
    }
    if let Some(back) = outcome.undo_back.take() {
        give_back_undo(state, back);
    }
    apply_browse_undo(state, &mut outcome, session);
    let save_error = outcome.error.take();
    let failed = outcome.failed;
    let toast = outcome.toast.take();
    if let Some(message) = save_error {
        state.toast(
            ToastKind::Error,
            format!(
                "Could not {}: {message}",
                failed.unwrap_or("save the change")
            ),
        );
        return;
    }
    if let Some((kind, text)) = toast {
        state.toast(kind, text);
    }
}

fn apply_browse_undo(
    state: &mut AppState,
    outcome: &mut Outcome,
    session: Vec<Card>,
) {
    if outcome.reshaped {
        state.browse.undo = None;
    } else if let Some(removed) = outcome.removed.take() {
        state.browse.undo = Some(UndoEntry::Removed {
            removed,
            session,
            pruned: take(&mut outcome.pruned),
        });
    } else if !outcome.tags.is_empty() {
        state.browse.undo = Some(UndoEntry::Tags {
            before: take(&mut outcome.tags),
        });
    } else if !outcome.before.is_empty() {
        state.browse.undo = Some(UndoEntry::Cards {
            before: take(&mut outcome.before),
            session,
        });
    }
    if let Some((failed_before, failed_session)) = outcome.retry.take() {
        state.browse.undo = Some(UndoEntry::Cards {
            before: failed_before,
            session: failed_session,
        });
    }
}

pub fn refresh_writes(state: &mut AppState, kind: AfterWrite) {
    if kind == AfterWrite::Session {
        note_collection_change(state);
        state.statistics.mark_stale();
        state.decks_ui.mark_stale();
        return;
    }
    let prompt = state.browse.prompt.take();
    state.reload_collection();
    state.browse.prompt = prompt;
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

fn failed(error: StoreError) -> Outcome {
    Outcome {
        error: Some(error),
        ..Outcome::default()
    }
}

fn load_cards(store: &dyn Store, ids: &[Id]) -> Result<Vec<Card>, StoreError> {
    store
        .cards_with_notes(ids)
        .map(|loaded| loaded.into_iter().map(|(card, _)| card).collect())
}

type LoadedNotes = Vec<(Card, Note)>;

fn load_notes(
    store: &dyn Store,
    ids: &[Id],
) -> Result<LoadedNotes, StoreError> {
    store.cards_with_notes(ids)
}

fn picked(ids: &[Id]) -> HashSet<Id> {
    ids.iter().copied().collect()
}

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
        if let Err(error) = apply_group_tags(store, &group) {
            outcome.error = Some(error);
            return outcome;
        }
    }
    outcome
}

struct TagChange {
    add: Vec<String>,
    remove: Vec<String>,
    notes: Vec<Id>,
}

impl TagChange {
    const fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }

    fn apply(&self, store: &mut dyn Store) -> Result<usize, StoreError> {
        let mut changed = 0;
        if !self.remove.is_empty() {
            changed = changed.max(store.edit_note_tags(
                &self.notes,
                &ranki_model::TagEdit::removing(&self.remove),
            )?);
        }
        if !self.add.is_empty() {
            changed = changed.max(store.edit_note_tags(
                &self.notes,
                &ranki_model::TagEdit::adding(&self.add),
            )?);
        }
        Ok(changed)
    }
}

fn apply_group_tags(
    store: &mut dyn Store,
    group: &TagChange,
) -> Result<usize, StoreError> {
    group.apply(store)
}

fn has_tag(tags: &[String], wanted: &str) -> bool {
    let key = wanted.to_lowercase();
    tags.iter().any(|tag| tag.to_lowercase() == key)
}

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

fn finish_grade_log(state: &mut AppState, log: Option<(Id, Id)>) {
    let Some((card_id, log_id)) = log else {
        return;
    };
    patch_log(&mut state.review.undo, card_id, log_id);
    if state.review.grade_in_flight == Some(card_id) {
        state.review.grade_in_flight = None;
    }
}

fn apply_select_targets(state: &mut AppState, outcome: &Outcome) {
    if state.view != View::Review
        && let Some(id) = outcome.select_deck
    {
        state.selected = Some(id);
        state.add.deck_id = Some(id);
    }
    if let Some(id) = outcome.select_model
        && outcome.model_from.as_ref()
            == state
                .note_types
                .draft
                .as_ref()
                .map(note_types::Draft::model)
                .as_ref()
    {
        state.note_types.selection.select(id);
    }
}

fn apply_reschedule(
    state: &mut AppState,
    outcome: &Outcome,
    save_failed: bool,
) {
    if !save_failed && let Some(deck) = outcome.reschedule {
        state.confirmation = Some(Confirmation::RescheduleDeck { deck });
    }
}

fn apply_saved_draft(
    state: &mut AppState,
    outcome: &Outcome,
    save_failed: bool,
) {
    let Some(note_id) = outcome.saved else {
        return;
    };
    let untouched = match outcome.saved_draft.as_ref() {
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

fn give_back_undo(state: &mut AppState, back: UndoBack) {
    let generation = match &back {
        UndoBack::Grade { generation, .. }
        | UndoBack::SetAside { generation, .. } => *generation,
    };
    if generation != state.review.generation {
        return;
    }
    state.review.set_undo_in_flight(false);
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
