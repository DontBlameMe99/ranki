//! Browse actions: deck folding, row selection, and the card writes the
//! shortcuts and the card menu share.

use std::time::{SystemTime, UNIX_EPOCH};

use ranki_model::{Card, CardQueue, Id, StoreError};
use ranki_motion::animations;
use rune::{Key, KeyEvent, PointerPress, Tx};

use crate::app::{
    SetAside, State as AppState, ToastKind, UiAction, View, dispatch,
    set_aside_for_key,
};
use crate::{add_card, review};

use super::{
    CardMenu, UndoEntry,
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

pub(super) fn toggle_group(state: &mut AppState, path: &str, tx: &mut Tx) {
    let opening = !state.browse.expanded.remove(path);
    if opening {
        let _ = state.browse.expanded.insert(path.to_owned());
    }
    rebuild_browse_entries(state);
    let visible = state.browse.visible.clone();
    let _ = load_visible_rows(state, visible);
    if opening {
        tx.instant();
    } else {
        tx.motion(animations().fold.layout);
    }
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
        state.browse.selection.select(id);
    }
    open_selection_menu(state, at);
}

/// Opens the action menu for the current selection, anchored at `at`.
pub(super) fn open_selection_menu(state: &mut AppState, at: PointerPress) {
    let Some(id) = state.browse.selection.primary().copied() else {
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
        ids: state.browse.selection.items().to_vec(),
        at,
    });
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
    let cards = load_cards(state, ids);
    let mut changed = 0_usize;
    let mut skipped = 0_usize;
    let mut converted = Vec::new();
    let mut dropped = Vec::new();
    let mut failure = None;
    for note_id in distinct_notes(&cards) {
        let mut note = match state.store.note(note_id) {
            Ok(Some(note)) => note,
            Ok(None) => continue,
            Err(error) => {
                failure = Some(error);
                continue;
            }
        };
        if note.model_id == model.id {
            continue;
        }
        note.fields = carry_fields(&note.fields, model.fields.len());
        note.model_id = model.id;
        let mut kept = model.card_ordinals(&note.fields);
        kept.sort_unstable();
        if kept.is_empty() {
            skipped = skipped.saturating_add(1);
            continue;
        }
        match state.store.update_note_type(&note) {
            Ok(removed) => {
                converted.push(note_id);
                changed = changed.saturating_add(1);
                dropped.extend(removed);
            }
            Err(error) => failure = Some(error),
        }
    }
    if changed > 0 {
        // The type change reshaped the cards, so an older entry no longer
        // describes what is on screen.
        state.browse.undo = None;
    }
    let failed = failure.is_some();
    let _ = finish(state, &dropped, failure);
    review::reload_stage_for(state, &converted);
    if failed {
        // The error toast stands alone instead of hiding behind a result.
        return;
    }
    let noun = if changed == 1 { "note" } else { "notes" };
    if changed == 0 {
        let message = if skipped == 0 {
            String::from("Nothing to change")
        } else {
            format!(
                "Nothing changed: {skipped} {} would make no cards",
                if skipped == 1 { "note" } else { "notes" }
            )
        };
        state.toast(ToastKind::Warning, message);
        return;
    }
    let skipped_note = if skipped == 0 {
        String::new()
    } else {
        format!(", {skipped} skipped")
    };
    state.toast(
        ToastKind::Success,
        format!("{changed} {noun} changed to {}{skipped_note}", model.name),
    );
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
    let before = load_cards(state, ids);
    let mut written = Vec::new();
    let mut failure = None;
    for mut card in before.iter().cloned() {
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
    let session = finish(state, &written, failure);
    remember(state, before, &written, session);
    report(state, moved, ("moved", "move"));
}

/// Suspends the cards, or restores them when they are suspended.
pub(super) fn suspend_cards(state: &mut AppState, ids: &[Id], suspend: bool) {
    let before = load_cards(state, ids);
    let mut written = Vec::new();
    let mut failure = None;
    for mut card in before.iter().cloned() {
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
    let session = finish(state, &written, failure);
    remember(state, before, &written, session);
    report(state, changed, (done, verb));
}

/// Buries the cards for the rest of the day, or brings them back.
pub(super) fn bury_cards(state: &mut AppState, ids: &[Id], bury: bool) {
    let before = load_cards(state, ids);
    let candidates = before
        .iter()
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
            let session = finish(state, &candidates, None);
            remember(state, before, &candidates, session);
            report(state, changed, (done, verb));
        }
        Err(error) => {
            finish(state, &[], Some(error));
        }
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
    let before = note_tags(state, &notes);
    match state.store.edit_note_tags(&notes, add, remove) {
        Ok(0) => {
            finish(state, &[], None);
            state.toast(ToastKind::Warning, String::from("No tags changed"));
        }
        Ok(changed) => {
            finish(state, &[], None);
            state.browse.undo = Some(UndoEntry::Tags { before });
            let noun = if changed == 1 { "note" } else { "notes" };
            state.toast(
                ToastKind::Success,
                format!("Tags saved on {changed} {noun}"),
            );
        }
        Err(error) => {
            finish(state, &[], Some(error));
        }
    }
}

/// Removes cards, reloads the collection, and reports the result.
pub fn remove_cards(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    if ids.is_empty() {
        return;
    }
    let removed = match state.store.remove_cards(ids) {
        Ok(removed) => removed,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove card: {error}"),
            );
            return;
        }
    };
    let gone = removed.cards.iter().map(|card| card.id).collect::<Vec<_>>();
    let count = gone.len();
    state.browse.selection.clear();
    state.browse.menu = None;
    let session = review::forget_cards(state, &gone);
    state.browse.undo = Some(UndoEntry::Removed { removed, session });
    state.reload_collection();
    refresh_browse(state);
    let message = if count == 1 {
        String::from("Card removed")
    } else {
        format!("Removed {count} cards")
    };
    state.toast(ToastKind::Success, message);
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
    distinct_notes(&load_cards(state, ids))
}

/// The distinct notes behind `cards`, in the order they first appear.
fn distinct_notes(cards: &[Card]) -> Vec<Id> {
    let mut notes = Vec::new();
    for card in cards {
        if !notes.contains(&card.note_id) {
            notes.push(card.note_id);
        }
    }
    notes
}

/// The tags each of `notes` had, so an undo can put them back.
fn note_tags(state: &AppState, notes: &[Id]) -> Vec<(Id, Vec<String>)> {
    notes
        .iter()
        .filter_map(|id| {
            let note = state.store.note(*id).ok().flatten()?;
            Some((note.id, note.tags))
        })
        .collect()
}

/// Keeps the cards a write changed, so Ctrl Z can put them back.
#[expect(
    clippy::too_many_arguments,
    reason = "the entry names the cards, what changed, and what left the session"
)]
fn remember(
    state: &mut AppState,
    before: Vec<Card>,
    written: &[Id],
    session: Vec<Card>,
) {
    if written.is_empty() {
        return;
    }
    let changed = before
        .into_iter()
        .filter(|card| written.contains(&card.id))
        .collect();
    state.browse.undo = Some(UndoEntry::Cards {
        before: changed,
        session,
    });
}

/// Reverses the last write this screen made.
fn undo(state: &mut AppState) {
    let Some(entry) = state.browse.undo.take() else {
        return;
    };
    let reversed = match entry {
        UndoEntry::Cards { before, session } => {
            restore_cards_state(state, &before).map(|()| session)
        }
        UndoEntry::Tags { before } => {
            restore_tags(state, &before).map(|()| Vec::new())
        }
        UndoEntry::Removed { removed, session } => {
            state.store.restore_removed(&removed).map(|()| session)
        }
    };
    state.browse.menu = None;
    state.reload_collection();
    refresh_browse(state);
    match reversed {
        Ok(session) => review::restore_cards(state, &session),
        Err(error) => {
            state.toast(ToastKind::Error, format!("Could not undo: {error}"));
        }
    }
}

/// Puts every card back the way `before` describes.
fn restore_cards_state(
    state: &mut AppState,
    before: &[Card],
) -> Result<(), StoreError> {
    let mut failure = None;
    for card in before {
        if let Err(error) = restore_card(state, card) {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Puts a card back the way `before` describes, keeping the stamps it has now.
fn restore_card(state: &mut AppState, before: &Card) -> Result<(), StoreError> {
    let Some(mut card) = state.store.card(before.id)? else {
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
    state.store.update_card(&card, now_secs())
}

/// Puts each note's tags back, one write per distinct change.
fn restore_tags(
    state: &mut AppState,
    before: &[(Id, Vec<String>)],
) -> Result<(), StoreError> {
    let mut groups: Vec<TagChange> = Vec::new();
    for (note_id, tags) in before {
        let Some(note) = state.store.note(*note_id)? else {
            continue;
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
        state
            .store
            .edit_note_tags(&group.notes, &group.add, &group.remove)?;
    }
    Ok(())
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

/// Reloads the collection and the table after a write, and reports a failure.
///
/// `written` is the cards the write changed: only those leave the session, so a
/// tag edit, a no-op and a failed write keep the queue as it was. Returns the
/// cards the write dropped from the session.
fn finish(
    state: &mut AppState,
    written: &[Id],
    failure: Option<ranki_model::StoreError>,
) -> Vec<Card> {
    let session = review::forget_cards(state, written);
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
    session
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
