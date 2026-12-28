use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use ranki_core::Store;
use ranki_format::csv::Csv;
use ranki_format::shared::PackageState;
use ranki_model::{Deck, DeckStats, ExamStatus, Id};
use rune::{PointerPress, TextEdit};

use crate::app::{State as AppState, ToastKind, now_secs};

use super::tree::{DeckRow, add_stats};

const FORECAST_DAYS: usize = 7;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageOptions {
    scheduling: bool,
    media: bool,
}

impl PackageOptions {
    pub const fn media_only() -> Self {
        Self {
            scheduling: false,
            media: true,
        }
    }

    pub const fn scheduling(self) -> bool {
        self.scheduling
    }

    pub const fn media(self) -> bool {
        self.media
    }

    pub const fn toggle_scheduling(&mut self) {
        self.scheduling = !self.scheduling;
    }

    pub const fn toggle_media(&mut self) {
        self.media = !self.media;
    }
}

#[derive(Clone, Copy)]
pub struct MenuState {
    pub(super) id: Id,
    pub(super) at: Option<PointerPress>,
    pub(super) lit: bool,
}

impl MenuState {
    pub const fn lit_for(&self, id: Id) -> bool {
        self.lit && self.id == id
    }
}

#[derive(Clone, Copy)]
pub struct Export {
    pub deck: Id,
    pub options: PackageOptions,
}

impl Export {
    pub const fn new(deck: Id) -> Self {
        Self {
            deck,
            options: PackageOptions::media_only(),
        }
    }
}

pub struct CsvImport {
    pub path: PathBuf,
    pub csv: Csv,
    pub deck_id: Id,
    pub model_id: Id,
    pub mapping: Vec<Option<usize>>,
}

pub struct Import {
    pub path: PathBuf,
    pub options: PackageOptions,
}

impl Import {
    pub const fn new(path: PathBuf) -> Self {
        Self {
            path,
            options: PackageOptions::media_only(),
        }
    }
}

pub(super) enum ArchiveJob {
    Import {
        path: PathBuf,
        collection: PathBuf,
        media_dir: PathBuf,
        name: String,
        state: Option<PackageState>,
        options: ranki_format::ImportOptions,
    },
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
    pub cursor: Option<String>,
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
    pub(super) job_result: Arc<Mutex<VecDeque<ArchiveResult>>>,
    pub(super) archive_jobs: usize,
    pub rename_edit: TextEdit,
    pub create_error: Option<String>,
    pub csv: Option<CsvImport>,
    pub export: Option<Export>,
    pub import: Option<Import>,
    pub(super) rows: RefCell<Vec<DeckRow>>,
    pub(super) offsets: RefCell<Arc<[f32]>>,
    pub(super) revision: Cell<u64>,
    pub(super) row_signature: Cell<Option<u64>>,
    pub(super) dirty: Cell<bool>,
    pub(super) replaced: Cell<bool>,
    import_running: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            search: TextEdit::new(""),
            cursor: None,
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
            job_result: Arc::new(Mutex::new(VecDeque::new())),
            archive_jobs: 0,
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
            row_signature: Cell::new(None),
            dirty: Cell::new(true),
            replaced: Cell::new(false),
            import_running: false,
        }
    }
}

#[derive(Default)]
pub struct Counts {
    pub stats: Vec<DeckStats>,
    pub forecast: Vec<usize>,
    pub forecast_done_today: usize,
    pub totals: DeckStats,
    pub exam: Option<Vec<ExamStatus>>,
    pub today: i64,
    pub collection_start: i64,
}

fn stats_each(decks: &[Deck], store: &dyn Store, now: i64) -> Vec<DeckStats> {
    decks
        .iter()
        .map(|deck| store.stats(Some(deck.id), now).unwrap_or_default())
        .collect()
}

fn stats_from_totals(
    decks: &[Deck],
    totals: Vec<(Id, DeckStats)>,
) -> Vec<DeckStats> {
    let lookup = totals.into_iter().collect::<HashMap<_, _>>();
    decks
        .iter()
        .map(|deck| lookup.get(&deck.id).copied().unwrap_or_default())
        .collect()
}

fn nested_deck(deck: &Deck, names: &HashSet<&str>) -> bool {
    deck.name.match_indices("::").any(|(index, _)| {
        deck.name
            .get(..index)
            .is_some_and(|prefix| names.contains(prefix))
    })
}

impl Counts {
    #[must_use]
    pub fn read(store: &dyn Store, decks: &[Deck], now: i64) -> Self {
        let stats = store.deck_stats(now).map_or_else(
            |_| stats_each(decks, store, now),
            |totals| stats_from_totals(decks, totals),
        );

        let forecast =
            store.due_forecast(FORECAST_DAYS, now).unwrap_or_default();
        let names = decks
            .iter()
            .map(|deck| deck.name.as_str())
            .collect::<HashSet<_>>();
        let mut totals = DeckStats::default();
        for (_, stat) in decks
            .iter()
            .zip(stats.iter())
            .filter(|(deck, _)| !nested_deck(deck, &names))
        {
            add_stats(&mut totals, *stat);
        }
        Self {
            stats,
            forecast: forecast.counts,
            forecast_done_today: forecast.done_today,
            totals,
            exam: store.exam_status(now).ok(),
            today: i64::from(store.timing(now).map_or(0, |t| t.days_elapsed)),
            collection_start: store.collection_created().unwrap_or(0),
        }
    }
}

pub fn refresh(state: &mut AppState) {
    state.ui_decks_state_refresh();
}

pub fn apply(state: &mut AppState, counts: Counts) {
    state.ui_decks_state_apply(counts);
}

pub fn needs_refresh(state: &AppState) -> bool {
    state.ui_decks_state_needs_refresh()
}

pub fn poll(state: &mut AppState) -> bool {
    if state.decks_ui.archive_jobs == 0 {
        return false;
    }
    let results: Vec<ArchiveResult> = {
        let mut guard = state
            .decks_ui
            .job_result
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.drain(..).collect()
    };
    if results.is_empty() {
        return false;
    }
    state.decks_ui.archive_jobs =
        state.decks_ui.archive_jobs.saturating_sub(results.len());
    for result in results {
        handle_archive_result(state, result);
    }
    true
}

fn handle_archive_result(state: &mut AppState, result: ArchiveResult) {
    match result {
        ArchiveResult::Import { name, result } => {
            state.set_import_running(false);
            match result {
                Ok(message) => {
                    state.reload_collection();
                    state.statistics.mark_stale();
                    state.browse_mark_stale();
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
            state.set_import_running(false);
            state.reload_collection();
            state.statistics.mark_stale();
            state.browse_mark_stale();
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
}

impl State {
    pub fn invalidate(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.dirty.set(true);
    }

    pub fn reflow(&self) {
        self.dirty.set(true);
    }

    pub fn replace(&self) {
        self.invalidate();
        self.replaced.set(true);
    }

    pub fn mark_stale(&mut self) {
        self.stale = true;
        self.replace();
    }

    pub const fn mark_fresh(&mut self) {
        self.stale = false;
    }
    #[must_use]
    pub const fn import_running(&self) -> bool {
        self.import_running
    }

    pub const fn set_import_running(&mut self, running: bool) {
        self.import_running = running;
    }
}

impl AppState {
    pub fn ui_decks_state_apply(&mut self, counts: Counts) {
        let ui = &mut self.decks_ui;
        // A refresh that read the same numbers must not bust the row cache
        // or rekey the virtual list: polls run this every second, and the
        // rows on screen are already right.
        let unchanged = ui.stats == counts.stats
            && ui.forecast == counts.forecast
            && ui.forecast_done_today == counts.forecast_done_today
            && ui.totals == counts.totals
            && counts.exam.as_ref().is_none_or(|exam| exam == &ui.exam)
            && ui.today == counts.today
            && ui.collection_start == counts.collection_start;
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
        if !unchanged {
            ui.replace();
        }
    }

    pub fn ui_decks_state_needs_refresh(&self) -> bool {
        if self.startup_load.pending() {
            return false;
        }
        if self.decks_ui.stale {
            return true;
        }
        let today = self
            .store
            .timing(now_secs())
            .map_or(self.decks_ui.today, |timing| {
                i64::from(timing.days_elapsed)
            });
        today != self.decks_ui.today
    }

    pub fn ui_decks_state_refresh(&mut self) {
        if self.startup_load.pending() {
            return;
        }
        let counts = Counts::read(self.store.as_ref(), &self.decks, now_secs());
        apply(self, counts);
    }
}
