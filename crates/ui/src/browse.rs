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

use crate::app::{State as AppState, View};
use crate::selection::Selection;

use self::{
    actions::{finish_write, undo},
    data::{BrowseEntry, BrowseHit, BrowserRow},
    query::{dispatch_query, poll, refresh_browse},
};

pub use self::actions::{handle, remove_cards};
pub use self::writes::Queue;

#[cfg(test)]
pub use self::query::queue_result;

/// Delay between a search edit and running the query, in seconds.
const DEBOUNCE: f64 = 0.120;
/// Card rows loaded when a search first opens, before layout reports the viewport.
const INITIAL_ROWS: usize = 64;
/// Minimum table width needed for the desktop row columns and card indent.
const MIN_WIDE_TABLE_WIDTH: f32 = 420.0;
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

#[derive(Clone, Debug)]
struct CardMenu {
    id: Id,
    note_id: Id,
    front: String,
    /// The cards the menu acts on.
    ids: Vec<Id>,
    at: PointerPress,
}

/// A prompt the selection opens: the deck to move to, the note type to
/// become, or the tags to add or remove.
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
        remove: bool,
    },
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
    /// What a removal deleted, and the cards it dropped from the session.
    Removed {
        removed: RemovedCards,
        session: Vec<Card>,
    },
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "loading and the owed undo are independent screen flags"
)]
#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    pub hits: Vec<BrowseHit>,
    pub entries: Vec<BrowseEntry>,
    pub rows: HashMap<Id, BrowserRow>,
    pub expanded: HashSet<String>,
    pub last_query: Option<String>,
    pub selection: Selection<Id>,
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
    /// Writes the window runs off its own thread.
    pub queue: Queue,
    /// The last write this screen made, until Ctrl Z reverses it.
    undo: Option<UndoEntry>,
    /// Whether Ctrl Z arrived while the write it should reverse was still
    /// owed, so it runs when the newest write reports back.
    undo_owed: bool,
}

/// Invalidates the cached result set and rebuilds it from the current query.
pub fn refresh(state: &mut AppState) {
    state.browse.mark_stale();
    refresh_browse(state);
    state.browse.search.focused = true;
}

/// Called from the app's poll loop. Commits a finished worker result, dispatches
/// one query once its debounce expires, and keeps asking for wakes while that
/// query is in flight.
pub fn tick(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if state.view != View::Browse {
        return false;
    }
    let mut changed = poll(state);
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
    while let Some(outcome) = state.browse.queue.poll() {
        finish_write(state, outcome);
        changed = true;
    }
    // Ctrl Z pressed while a write was owed reverses that write, now that the
    // entry describing it exists.
    if state.browse.undo_owed && state.browse.queue.pending() == 0 {
        state.browse.undo_owed = false;
        undo(state);
        changed = true;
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

    pub(crate) fn restore_ui(
        &mut self,
        expanded: &[String],
        selected: Option<Id>,
    ) {
        self.expanded = expanded.iter().cloned().collect();
        self.selection = Selection::from_saved(selected);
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

    #[cfg(test)]
    pub fn menu_id(&self) -> Option<Id> {
        self.menu.as_ref().map(|menu| menu.id)
    }
}
