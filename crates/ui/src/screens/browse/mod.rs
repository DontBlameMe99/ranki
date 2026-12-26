mod actions;
mod data;
mod detail;
mod metrics;
mod query;
mod table;
mod view;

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
    data::{BrowseEntry, BrowseHit, BrowserRow},
    query::{dispatch_query, poll, refresh_browse},
};

pub use self::actions::{finish_write, refresh_writes};
pub use self::actions::{handle, navigation_keys, remove_cards, select_all};
pub use self::view::{overlays, view};
pub use crate::{
    AfterWrite, FailedGrade, Outcome, Queue, UndoBack, queue_write,
};

#[cfg(test)]
pub use self::query::queue_result;

const DEBOUNCE: f64 = 0.120;
const INITIAL_ROWS: usize = 64;
const MIN_WIDE_TABLE_WIDTH: f32 = 520.0;
const IN_FLIGHT_POLL_SECONDS: f64 = 0.05;
const WRITE_POLL_SECONDS: f64 = 0.05;

pub type BrowseResult = Result<Vec<BrowseCard>, String>;

pub struct QueryResult {
    pub generation: u64,
    pub query: String,
    pub modified: i64,
    pub result: BrowseResult,
}

type PendingResult = Arc<Mutex<Option<QueryResult>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuspendChoice {
    Suspend,
    Unsuspend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuryChoice {
    Bury,
    Unbury,
}

#[derive(Clone, Debug)]
struct CardMenu {
    id: Id,
    note_id: Id,
    front: String,
    suspend: SuspendChoice,
    bury: BuryChoice,
    ids: Vec<Id>,
    at: PointerPress,
}

#[derive(Clone, Debug)]
enum Prompt {
    Deck {
        ids: Vec<Id>,
        choice: Option<Id>,
        open: bool,
    },
    NoteType {
        ids: Vec<Id>,
        choice: Option<Id>,
        open: bool,
    },
    Tags {
        ids: Vec<Id>,
        original: Vec<String>,
    },
    Reschedule {
        ids: Vec<Id>,
    },
    SetDue {
        ids: Vec<Id>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowseSort {
    #[default]
    Field,
    Due,
    Interval,
    Reps,
}

#[derive(Clone, Debug)]
pub enum UndoEntry {
    Cards {
        before: Vec<Card>,
        session: Vec<Card>,
    },
    Tags {
        before: Vec<(Id, Vec<String>)>,
    },
    Removed {
        removed: RemovedCards,
        session: Vec<Card>,
        pruned: Vec<ranki_format::PrunedMedia>,
    },
}

#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    pub hits: Vec<BrowseHit>,
    pub entries: Vec<BrowseEntry>,
    pub rows: HashMap<Id, BrowserRow>,
    pub expanded: HashSet<String>,
    pub last_query: Option<String>,
    pub selection: Selection<Id>,
    pub(super) selecting: bool,
    pub(super) toggled_tap: bool,
    pub error: Option<String>,
    pub generation: u64,
    pub revision: u64,
    pub visible: Range<usize>,
    pub(super) loading: bool,
    pub query: Option<String>,
    pub modified: Option<i64>,
    result: PendingResult,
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
    sort: BrowseSort,
    sort_descending: bool,
    day: i64,
    day_checked_at: i64,
    pub queue: Queue,
    pub refresh_owed: Vec<AfterWrite>,
    undo: Option<UndoEntry>,
}

pub fn refresh(state: &mut AppState) {
    state.ui_browse_refresh();
}

pub fn current_day(state: &AppState, secs: i64) -> i64 {
    state.ui_browse_current_day(secs)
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

pub fn poll_writes(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let mut kinds: Vec<AfterWrite> = Vec::new();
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
    if state.review.sync_owed() && state.browse.queue.pending() == 0 {
        state.review.set_sync_owed(false);
        review::sync_after_session(state, tx);
    }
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

    pub fn clear_transient(&mut self) {
        self.menu = None;
        self.prompt = None;
        self.selecting = false;
        self.toggled_tap = false;
    }
    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    pub fn clear_undo(&mut self) {
        self.undo = None;
    }
    pub const fn selecting(&self) -> bool {
        self.selecting
    }

    pub const fn toggled_tap(&self) -> bool {
        self.toggled_tap
    }

    pub const fn set_selecting(&mut self, on: bool) {
        self.selecting = on;
        if !on {
            self.toggled_tap = false;
        }
    }

    pub const fn set_toggled_tap(&mut self, on: bool) {
        self.toggled_tap = self.selecting && on;
    }
}

impl AppState {
    pub fn ui_browse_current_day(&self, secs: i64) -> i64 {
        self.store
            .timing(secs)
            .map_or(self.browse.day, |timing| i64::from(timing.days_elapsed))
    }

    pub fn ui_browse_refresh(&mut self) {
        self.browse.mark_stale();
        refresh_browse(self);
    }
}
