//! Decks screen state: counts, search, menus, and the package job slot.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

use ranki_model::{Deck, DeckStats, ExamStatus, Id, Store};
use rune::{Live, PointerPress, TextEdit, Tx};

use crate::app::{State as AppState, ToastKind};

use super::{
    csv_import, pull,
    style::unix_now,
    tree::{DeckRow, add_stats},
};

const FORECAST_DAYS: usize = 7;

/// Where a deck menu was opened. A pointer press anchors it at that point,
/// keyboard activation anchors it to the three-dot button.
#[derive(Clone, Copy)]
pub struct MenuState {
    pub(super) id: Id,
    pub(super) at: Option<PointerPress>,
    /// The three-dot button opened the menu, so the button holds its open
    /// shade. A right click on the row leaves the button alone.
    pub(super) lit: bool,
}

impl MenuState {
    /// Whether this menu was opened from `id`'s three-dot button, so the
    /// button holds its open shade.
    pub const fn lit_for(&self, id: Id) -> bool {
        self.lit && self.id == id
    }
}

/// The deck export dialog: the deck it writes and Anki's two package choices.
#[derive(Clone, Copy)]
pub struct Export {
    pub deck: Id,
    pub with_scheduling: bool,
    pub with_media: bool,
}

impl Export {
    /// A new dialog, off on scheduling and on media, as Anki opens it.
    pub const fn new(deck: Id) -> Self {
        Self {
            deck,
            with_scheduling: false,
            with_media: true,
        }
    }
}

/// The package import dialog: the file waiting and Anki's two choices.
pub struct Import {
    pub path: PathBuf,
    pub with_scheduling: bool,
    pub with_media: bool,
}

impl Import {
    /// A new dialog, off on scheduling and on media, as Anki opens it.
    pub const fn new(path: PathBuf) -> Self {
        Self {
            path,
            with_scheduling: false,
            with_media: true,
        }
    }
}

/// A package job running off the UI thread.
pub(super) enum ArchiveJob {
    Import {
        path: PathBuf,
        collection: PathBuf,
        media_dir: PathBuf,
        name: String,
        /// The package's state before the import reads it.
        state: Option<ranki_format::shared::PackageState>,
        options: ranki_format::ImportOptions,
    },
    /// Notes already mapped from a CSV file, written through the store.
    ImportCsv {
        collection: PathBuf,
        notes: Vec<ranki_model::NewNote>,
        name: String,
    },
    Export {
        file: rune::FileHandle,
        collection: PathBuf,
        media_dir: PathBuf,
        name: String,
        id: Id,
        options: ranki_format::ExportOptions,
    },
}

/// The message a finished package job leaves for the UI thread to adopt.
pub(super) enum ArchiveResult {
    Import {
        name: String,
        result: Result<String, String>,
    },
    ImportCsv {
        name: String,
        result: Result<String, String>,
    },
    Export {
        result: Result<String, String>,
    },
}

pub struct State {
    pub search: TextEdit,
    pub menu: Option<MenuState>,
    pub stats: Vec<DeckStats>,
    pub exam: Vec<ExamStatus>,
    pub forecast: Vec<usize>,
    pub forecast_done_today: usize,
    pub totals: DeckStats,
    pub collection_start: i64,
    pub today: i64,
    pub stale: bool,
    pub create_open: bool,
    pub rename: Option<Id>,
    pub create_edit: TextEdit,
    pub(super) job_result: Arc<Mutex<Option<ArchiveResult>>>,
    pub rename_edit: TextEdit,
    pub create_error: Option<String>,
    /// The CSV file waiting for a deck, a note type, and a column mapping.
    pub csv: Option<csv_import::Import>,
    /// The deck waiting for the export dialog's choices.
    pub export: Option<Export>,
    /// The package waiting for the import dialog's choices.
    pub import: Option<Import>,
    // `view` rebuilds this cache with only `&self`.
    pub(super) rows: RefCell<Vec<DeckRow>>,
    pub(super) offsets: RefCell<Arc<[f32]>>,
    pub(super) revision: Cell<u64>,
    pub(super) dirty: Cell<bool>,
    /// The rows on screen were replaced rather than folded, so the table keeps
    /// the page where it is instead of anchoring to a row that left.
    pub(super) replaced: Cell<bool>,
    /// Pull-to-refresh spinner rotation in radians, fade, and drop. The
    /// scroll observer moves these live, so a pull costs no view run.
    pub pull_spin: Live<f32>,
    pub pull_fade: Live<f32>,
    pub pull_drop: Live<[f32; 2]>,
    pub(super) pull_track: Rc<Cell<pull::Track>>,
    /// The pull in hand has passed the refresh depth, so the label says to
    /// let go. Set by the poll, read by the view.
    pub pull_armed: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            search: TextEdit::new(""),
            menu: None,
            stats: Vec::new(),
            exam: Vec::new(),
            forecast: Vec::new(),
            forecast_done_today: 0,
            totals: DeckStats::default(),
            collection_start: 0,
            today: 0,
            stale: false,
            create_open: false,
            rename: None,
            create_edit: TextEdit::new(""),
            job_result: Arc::new(Mutex::new(None)),
            rename_edit: TextEdit::new(""),
            create_error: None,
            csv: None,
            export: None,
            import: None,
            rows: RefCell::new(Vec::new()),
            offsets: RefCell::new(Arc::from(
                Vec::<f32>::new().into_boxed_slice(),
            )),
            revision: Cell::new(0),
            dirty: Cell::new(true),
            replaced: Cell::new(false),
            pull_spin: Live::new(0.0),
            pull_fade: Live::new(0.0),
            pull_drop: Live::new([0.0, -18.0]),
            pull_track: Rc::new(Cell::new(pull::Track::default())),
            pull_armed: false,
        }
    }
}

/// The counts that drive the summary, forecast, and table.
#[derive(Default)]
pub struct Counts {
    pub stats: Vec<DeckStats>,
    pub forecast: Vec<usize>,
    pub forecast_done_today: usize,
    pub totals: DeckStats,
    /// Replaced only when `exam_status` read, so a failure keeps what is shown.
    pub exam: Option<Vec<ExamStatus>>,
    pub today: i64,
    pub collection_start: i64,
}

impl Counts {
    /// Reads every count the screen shows, on the caller's connection.
    #[must_use]
    pub fn read(store: &dyn Store, decks: &[Deck], now: i64) -> Self {
        let stats: Vec<DeckStats> = match store.deck_stats(now) {
            Ok(totals) => {
                let lookup = totals.into_iter().collect::<HashMap<_, _>>();
                decks
                    .iter()
                    .map(|deck| {
                        lookup.get(&deck.id).copied().unwrap_or_default()
                    })
                    .collect()
            }
            Err(_) => decks
                .iter()
                .map(|deck| store.stats(Some(deck.id), now).unwrap_or_default())
                .collect(),
        };
        let forecast =
            store.due_forecast(FORECAST_DAYS, now).unwrap_or_default();
        let names = decks
            .iter()
            .map(|deck| deck.name.as_str())
            .collect::<HashSet<_>>();
        let mut totals = DeckStats::default();
        for (deck, stat) in decks.iter().zip(stats.iter()) {
            let nested = deck.name.match_indices("::").any(|(index, _)| {
                deck.name
                    .get(..index)
                    .is_some_and(|prefix| names.contains(prefix))
            });
            if !nested {
                add_stats(&mut totals, *stat);
            }
        }
        Self {
            stats,
            forecast: forecast.counts,
            forecast_done_today: forecast.done_today,
            totals,
            exam: store.exam_status(now).ok(),
            today: i64::from(
                store.timing(now).map(|t| t.days_elapsed).unwrap_or(0),
            ),
            collection_start: store.collection_created().unwrap_or(0),
        }
    }
}

/// Recomputes the counts that drive the summary, forecast, and table.
pub fn refresh(state: &mut AppState) {
    if state.startup_load.pending() {
        return;
    }
    let counts = Counts::read(state.store.as_ref(), &state.decks, unix_now());
    apply(state, counts);
}

/// Draws counts read here or by the background startup read.
pub fn apply(state: &mut AppState, counts: Counts) {
    let ui = &mut state.decks_ui;
    ui.stats = counts.stats;
    ui.forecast = counts.forecast;
    ui.forecast_done_today = counts.forecast_done_today;
    ui.totals = counts.totals;
    if let Some(exam) = counts.exam {
        ui.exam = exam;
    }
    ui.today = counts.today;
    ui.collection_start = counts.collection_start;
    ui.stale = false;
    ui.replace();
}
pub fn needs_refresh(state: &AppState) -> bool {
    if state.startup_load.pending() {
        return false;
    }
    if state.decks_ui.stale {
        return true;
    }
    let today = state
        .store
        .timing(unix_now())
        .map(|timing| i64::from(timing.days_elapsed))
        .unwrap_or(state.decks_ui.today);
    today != state.decks_ui.today
}

/// Adopts a finished `.apkg` job. Returns whether the screen changed.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = pull::poll(state, tx);
    changed |= poll_archive(state);
    changed
}

/// Adopts a finished `.apkg` job. Returns whether the screen changed.
fn poll_archive(state: &mut AppState) -> bool {
    let result = state
        .decks_ui
        .job_result
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(result) = result else {
        return false;
    };
    match result {
        ArchiveResult::Import { name, result } => {
            state.import_running = false;
            match result {
                Ok(message) => {
                    state.reload_collection();
                    state.statistics.mark_stale();
                    state.browse.mark_stale();
                    refresh(state);
                    state.toast(ToastKind::Success, message);
                }
                Err(error) => state.toast(
                    ToastKind::Error,
                    format!("Could not import {name}: {error}"),
                ),
            }
        }
        ArchiveResult::ImportCsv { name, result } => {
            state.import_running = false;
            // A file that fails partway still leaves the rows it stored, so
            // the screen catches up on the error as well.
            state.reload_collection();
            state.statistics.mark_stale();
            state.browse.mark_stale();
            refresh(state);
            match result {
                Ok(message) => state.toast(
                    ToastKind::Success,
                    format!("{message} from {name}"),
                ),
                Err(error) => state.toast(
                    ToastKind::Error,
                    format!("Could not import {name}: {error}"),
                ),
            }
        }
        ArchiveResult::Export { result } => match result {
            Ok(message) => state.toast(ToastKind::Success, message),
            Err(message) => state.toast(ToastKind::Error, message),
        },
    }
    true
}

impl State {
    pub(crate) fn invalidate(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.dirty.set(true);
    }

    /// A deck opened or closed. The rows keep their keys, so the list needs no
    /// rekey and the rows below ride the fold instead of landing.
    pub(crate) fn reflow(&self) {
        self.dirty.set(true);
    }

    /// Replaces the rows on screen. Only a deck opening or closing folds its
    /// rows into or out of the table.
    pub(crate) fn replace(&self) {
        self.invalidate();
        self.replaced.set(true);
    }

    pub fn mark_stale(&mut self) {
        self.stale = true;
        self.replace();
    }
}
