//! Browse screen: card table, search, and the card detail panel.

mod actions;
mod data;
mod detail;
mod icons;
mod metrics;
mod query;
mod table;
mod view;
mod writes;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, Mutex};

use ranki_model::{BrowseCard, Card, Id, RemovedCards};
use rune::{PointerPress, TextEdit, Tx};

use crate::app::{State as AppState, View, now_secs};
use crate::review;
use crate::selection::Selection;

use self::{
    actions::{finish_write, refresh_writes},
    data::{BrowseEntry, BrowseHit, BrowserRow},
    query::{dispatch_query, poll, refresh_browse},
};

pub use self::actions::{handle, navigation_keys, queue_write, remove_cards};
pub use self::writes::{AfterWrite, FailedGrade, Outcome, Queue, UndoBack};

#[cfg(test)]
pub use self::query::queue_result;

/// Delay between a search edit and running the query, in seconds.
const DEBOUNCE: f64 = 0.120;
/// Card rows loaded when a search first opens, before layout reports the viewport.
const INITIAL_ROWS: usize = 64;
/// Minimum table width needed for the desktop row columns and card indent.
const MIN_WIDE_TABLE_WIDTH: f32 = 520.0;
/// How often a visible Browse screen asks to be woken while a query is in flight.
const IN_FLIGHT_POLL_SECONDS: f64 = 0.05;
/// How often the window asks to be woken while a write is still owed.
const WRITE_POLL_SECONDS: f64 = 0.05;

pub type BrowseResult = Result<Vec<BrowseCard>, String>;

pub struct QueryResult {
    pub generation: u64,
    pub query: String,
    pub modified: i64,
    pub result: BrowseResult,
}

type PendingResult = Arc<Mutex<Option<QueryResult>>>;

#[expect(
    clippy::struct_excessive_bools,
    reason = "bury and suspend directions are independent menu choices"
)]
#[derive(Clone, Debug)]
struct CardMenu {
    id: Id,
    note_id: Id,
    front: String,
    /// Whether every card the menu can act on is already buried, so the
    /// menu offers Unbury instead of Bury.
    unbury: bool,
    /// Whether every card the menu can act on is already suspended, so
    /// the menu offers Unsuspend instead of Suspend.
    unsuspend: bool,
    /// The cards the menu acts on.
    ids: Vec<Id>,
    at: PointerPress,
}

/// A prompt the selection opens: the deck to move to, the note type to
/// become, or the tags to edit.
#[derive(Clone, Debug)]
enum Prompt {
    Deck {
        ids: Vec<Id>,
        /// The deck chosen in the dropdown, if one is.
        choice: Option<Id>,
        /// Whether the dropdown's listbox is open.
        open: bool,
    },
    NoteType {
        ids: Vec<Id>,
        /// The note type chosen in the dropdown, if one is.
        choice: Option<Id>,
        /// Whether the dropdown's listbox is open.
        open: bool,
    },
    Tags {
        ids: Vec<Id>,
        /// The tags the prompt opened with, so saving can tell what the
        /// user added and removed.
        original: Vec<String>,
    },
    Reschedule {
        ids: Vec<Id>,
    },
    SetDue {
        ids: Vec<Id>,
    },
}

/// The column the browse table is sorted by. The default keeps the note
/// sort field order the table has always had.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowseSort {
    #[default]
    Field,
    Due,
    Interval,
    Reps,
}

/// One browse write, kept so Ctrl Z can put it back.
#[derive(Clone, Debug)]
pub enum UndoEntry {
    /// The scheduling each card had before a move, suspend, or bury.
    Cards {
        before: Vec<Card>,
        /// The cards the write dropped from the review session.
        session: Vec<Card>,
    },
    /// The tags each note had before a tag prompt wrote to it.
    Tags { before: Vec<(Id, Vec<String>)> },
    /// What a removal deleted, the cards it dropped from the session, and the
    /// media it moved to the trash.
    Removed {
        removed: RemovedCards,
        session: Vec<Card>,
        pruned: Vec<ranki_format::PrunedMedia>,
    },
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "loading and sort direction are independent table state"
)]
pub struct State {
    pub search: TextEdit,
    pub hits: Vec<BrowseHit>,
    pub entries: Vec<BrowseEntry>,
    pub rows: HashMap<Id, BrowserRow>,
    pub expanded: HashSet<String>,
    pub last_query: Option<String>,
    pub selection: Selection<Id>,
    /// Touch selection mode, entered by long-pressing a card row at a phone
    /// width. While it holds, a tap toggles the tapped card instead of
    /// selecting it alone, so the row menu's bulk actions act on every card
    /// picked by touch. It ends when the selection empties or a plain
    /// desktop-width click or an arrow key selects alone.
    pub selecting: bool,
    /// Set by a tap that toggles in touch selection mode and consumed by the
    /// next double press. Toggling the last selected card out ends the mode,
    /// so the second tap of the pair lands outside it and must not let that
    /// double press edit the card.
    pub toggled_tap: bool,
    pub error: Option<String>,
    /// Bumped whenever a new query or a reload starts, so old results are dropped.
    pub generation: u64,
    /// Bumped whenever the visible entry list is rebuilt.
    pub revision: u64,
    /// Entry range last reported by the virtual table.
    pub visible: Range<usize>,
    pub loading: bool,
    /// Query and collection stamp behind the cached hits.
    pub query: Option<String>,
    pub modified: Option<i64>,
    /// Result published by the debounced worker query.
    result: PendingResult,
    /// Generation of the query in flight on a worker, if any.
    in_flight: Option<u64>,
    #[cfg(test)]
    pub dispatches: usize,
    query_due: Option<f64>,
    menu: Option<CardMenu>,
    prompt: Option<Prompt>,
    tag_input: TextEdit,
    tag_chips: Vec<String>,
    schedule_input: TextEdit,
    due_input: TextEdit,
    /// The column the table sorts by, and whether that order is reversed.
    sort: BrowseSort,
    sort_descending: bool,
    /// Collection day the cached rows were labelled on. Due labels are
    /// relative to the day, so they expire when it rolls over.
    day: i64,
    day_checked_at: i64,
    /// Writes the window runs off its own thread.
    pub queue: Queue,
    /// Screen refreshes a reported write asked for while other writes
    /// were still owed. They drain when the queue empties.
    pub refresh_owed: Vec<writes::AfterWrite>,
    /// The last write this screen made, until Ctrl Z reverses it.
    undo: Option<UndoEntry>,
}

/// Invalidates the cached result set and rebuilds it from the current query.
pub fn refresh(state: &mut AppState) {
    state.browse.mark_stale();
    refresh_browse(state);
}

/// Called from the app's poll loop. Commits a finished worker result, dispatches
/// one query once its debounce expires, and keeps asking for wakes while that
/// query is in flight.
/// The collection day at `secs`, or the day the rows were labelled on
/// when the timing cannot be read.
pub fn current_day(state: &AppState, secs: i64) -> i64 {
    state
        .store
        .timing(secs)
        .map_or(state.browse.day, |timing| i64::from(timing.days_elapsed))
}

pub fn tick(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if state.view != View::Browse {
        return false;
    }
    let mut changed = poll(state);
    let now_secs = now_secs();
    if now_secs != state.browse.day_checked_at {
        state.browse.day_checked_at = now_secs;
        let today = current_day(state, now_secs);
        if state.browse.day == 0 {
            state.browse.day = today;
        } else if today != state.browse.day {
            state.browse.day = today;
            state.browse.modified = None;
        }
        if let Ok(timing) = state.store.timing(now_secs) {
            let until_rollover = f64::from(
                i32::try_from(timing.next_day_at.saturating_sub(now_secs))
                    .unwrap_or(i32::MAX)
                    .max(1),
            );
            tx.wake_at(now + until_rollover + 1.0);
        }
    }
    if state.browse.query_due.is_none_or(|due| now >= due) {
        state.browse.query_due = None;
        let needs_query = state.browse.query.as_deref()
            != Some(state.browse.search.text.as_str())
            || state.browse.modified != Some(state.collection_modified);
        if needs_query
            && state.browse.in_flight != Some(state.browse.generation)
        {
            dispatch_query(state);
            changed = true;
        }
    }
    if state.browse.in_flight == Some(state.browse.generation) {
        tx.wake_at(now + IN_FLIGHT_POLL_SECONDS);
    }
    changed
}

/// Called from the app's poll loop. Commits the writes the worker finished, so
/// the screen reads the collection again, and keeps asking for wakes while a
/// write is still owed.
pub fn poll_writes(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let mut kinds: Vec<writes::AfterWrite> = Vec::new();
    let mut studies: Vec<(Id, u64)> = Vec::new();
    while let Some(outcome) = state.browse.queue.poll() {
        if let Some(study) = outcome.study {
            studies.push(study);
        }
        let kind = outcome.after;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
        finish_write(state, outcome);
        changed = true;
    }
    if changed {
        for kind in kinds {
            refresh_writes(state, kind);
        }
    }
    // An auto-sync owed at session end runs only once the final grade has
    // landed, so its stamp read sees that grade.
    if state.review.sync_owed && state.browse.queue.pending() == 0 {
        state.review.sync_owed = false;
        review::sync_after_session(state, tx);
    }
    // A gathered study deck opens only once its write has landed, the deck
    // cache reads it back, and no newer session has taken its place.
    for (id, generation) in studies {
        if generation == state.review.generation {
            review::start(state, Some(id), tx);
        }
    }
    if state.browse.queue.pending() > 0 {
        tx.wake_at(now + WRITE_POLL_SECONDS);
    }
    changed
}

impl State {
    /// Writes that run beside the window, on the collection at `path`.
    #[must_use]
    pub fn with_background_writes(path: &Path) -> Self {
        Self {
            queue: Queue::background(path),
            ..Self::default()
        }
    }

    pub fn mark_stale(&mut self) {
        self.query = None;
        self.modified = None;
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.query_due = None;
        self.in_flight = None;
        self.prompt = None;
        if let Ok(mut guard) = self.result.lock() {
            *guard = None;
        }
    }

    /// Drops the card menu and any open prompt.
    ///
    /// Navigation clears these so a menu opened on this screen cannot
    /// draw over the next one.
    pub fn clear_transient(&mut self) {
        self.menu = None;
        self.prompt = None;
        self.selecting = false;
        self.toggled_tap = false;
    }
    /// Drops the card menu alone, as a menu row's action does before it runs.
    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    /// Drops the undo snapshot of the last browser write.
    ///
    /// A new study session replaces the queues the snapshot would
    /// restore into, so restoring across sessions would stage cards
    /// outside the new session's scope.
    pub fn clear_undo(&mut self) {
        self.undo = None;
    }
}
