//! Collection access that releases the SQLite file between calls.
//!
//! Anki opens its collection with an exclusive lock and WAL journaling. A
//! connection held open by another process keeps a WAL read lock and makes
//! Anki fail with `DBError: Anki already open, or media currently syncing`.
//! [`ReopeningCollection`] opens the file for one store call at a time by
//! default, so Anki can take the file while the store is idle. A session keeps
//! one connection for a burst of related calls and releases it in the
//! background afterwards.

use crate::Collection;
use ranki_model::AddNoteOptions;
use ranki_model::AnkiConfig;
use ranki_model::BrowseCard;
use ranki_model::Card;
use ranki_model::CardWithNote;
use ranki_model::Deck;
use ranki_model::DeckFsrsConfig;
use ranki_model::DeckPreset;
use ranki_model::DeckSettings;
use ranki_model::DeckStats;
use ranki_model::DeckSteps;
use ranki_model::DeckTotals;
use ranki_model::DueForecast;
use ranki_model::ExamPlan;
use ranki_model::ExamStatus;
use ranki_model::FilteredDeck;
use ranki_model::Id;
use ranki_model::LoadBalance;
use ranki_model::NewNote;
use ranki_model::Note;
use ranki_model::NoteModel;
use ranki_model::RemovedCards;
use ranki_model::RevLog;
use ranki_model::ReviewDecision;
use ranki_model::Settings;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_model::StoreError;
use ranki_model::Timing;
use rusqlite::Connection;
use rusqlite::OpenFlags;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;
use std::thread;
use std::thread::JoinHandle;
use std::time::Duration;

/// Store backed by a collection file, with no connection held between calls
/// unless a session is active.
pub struct ReopeningCollection {
    path: PathBuf,
    /// Whether the first call creates the collection a fresh install lacks.
    create: bool,
    session: RefCell<Option<Collection>>,
    closing: RefCell<Vec<JoinHandle<()>>>,
}

impl fmt::Debug for ReopeningCollection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReopeningCollection")
            .field("path", &self.path)
            .field("create", &self.create)
            .field("session", &self.session.borrow().is_some())
            .field("closing", &self.closing.borrow().len())
            .finish()
    }
}

impl ReopeningCollection {
    /// Binds the store to an existing collection file.
    #[must_use]
    pub fn new(path: &Path) -> Self {
        Self::binding(path, false)
    }

    /// Binds the store to a collection file, creating it when the first call
    /// finds nothing there.
    ///
    /// The launch read uses it, so a fresh install creates its collection on
    /// the thread that reads it instead of before the window opens.
    #[must_use]
    pub fn creating(path: &Path) -> Self {
        Self::binding(path, true)
    }

    fn binding(path: &Path, create: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            create,
            session: RefCell::new(None),
            closing: RefCell::new(Vec::new()),
        }
    }

    fn open(&self) -> Result<Collection, StoreError> {
        if self.create {
            Collection::open_or_create(&self.path)
        } else {
            Collection::open(&self.path)
        }
    }

    fn release(collection: Collection) -> Option<JoinHandle<()>> {
        thread::Builder::new()
            .name(String::from("ranki-store-close"))
            .spawn(move || drop(collection))
            .ok()
    }

    fn release_in_background(&self, collection: Collection) {
        if let Some(handle) = Self::release(collection) {
            self.closing.borrow_mut().push(handle);
        }
    }

    fn join_closing(&self) {
        for handle in self.closing.borrow_mut().drain(..) {
            let _ = handle.join();
        }
    }

    fn open_session(&self) -> Result<Collection, StoreError> {
        match self.open() {
            Ok(collection) => Ok(collection),
            Err(error) => {
                if self.closing.borrow().is_empty() {
                    return Err(error);
                }
                self.join_closing();
                self.open()
            }
        }
    }

    // Dropping the connection releases the WAL read lock. An explicit
    // checkpoint can fail while another client holds the collection.
    fn read<T>(
        &self,
        call: impl FnOnce(&Collection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.with_collection(|collection| call(collection))
    }

    fn write<T>(
        &self,
        call: impl FnOnce(&mut Collection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.with_collection(call)
    }

    fn with_collection<T>(
        &self,
        call: impl FnOnce(&mut Collection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        if let Some(collection) = self.session.borrow_mut().as_mut() {
            return call(collection);
        }
        let mut collection = self.open()?;
        let result = call(&mut collection);
        drop(collection);
        result
    }
}

impl Drop for ReopeningCollection {
    fn drop(&mut self) {
        if let Some(collection) = self.session.get_mut().take() {
            self.release_in_background(collection);
        }
        self.join_closing();
    }
}

macro_rules! read_methods {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)+) => {
        $(
            fn $name(&self, $($arg: $ty),*) -> $ret {
                self.read(|store| Store::$name(store, $($arg),*))
            }
        )+
    };
}

macro_rules! write_methods {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)+) => {
        $(
            fn $name(&mut self, $($arg: $ty),*) -> $ret {
                self.write(|store| Store::$name(store, $($arg),*))
            }
        )+
    };
}

impl Store for ReopeningCollection {
    read_methods! {
        decks() -> Result<Vec<Deck>, StoreError>;
        models() -> Result<Vec<NoteModel>, StoreError>;
        models_with_cards() -> Result<Vec<Id>, StoreError>;
        model_note_counts() -> Result<HashMap<Id, usize>, StoreError>;
        tags() -> Result<Vec<String>, StoreError>;
        tag_counts() -> Result<Vec<ranki_model::TagUsage>, StoreError>;
        unused_tags() -> Result<Vec<String>, StoreError>;
        find_cards(query: &str) -> Result<Vec<Id>, StoreError>;
        due_cards(deck_id: Option<Id>, limit: usize, now_secs: i64)
            -> Result<Vec<Card>, StoreError>;
        deck_cards(deck_id: Id) -> Result<Vec<Card>, StoreError>;
        card(id: Id) -> Result<Option<Card>, StoreError>;
        deck_steps(deck_id: Id) -> Result<DeckSteps, StoreError>;
        deck_fsrs_config(deck_id: Id)
            -> Result<Option<DeckFsrsConfig>, StoreError>;
        note(id: Id) -> Result<Option<Note>, StoreError>;
        cards_with_notes(ids: &[Id]) -> Result<Vec<CardWithNote>, StoreError>;
        browse_cards(query: &str) -> Result<Vec<BrowseCard>, StoreError>;
        review_history() -> Result<Vec<RevLog>, StoreError>;
        card_history(card_id: Id, limit: usize) -> Result<Vec<RevLog>, StoreError>;
        card_histories(ids: &[Id], limit_per_card: usize)
            -> Result<HashMap<Id, Vec<RevLog>>, StoreError>;
        last_reviews(ids: &[Id]) -> Result<HashMap<Id, i64>, StoreError>;
        due_forecast(days: usize, now_secs: i64) -> Result<DueForecast, StoreError>;
        stats(deck_id: Option<Id>, now_secs: i64) -> Result<DeckStats, StoreError>;
        deck_stats(now_secs: i64) -> Result<DeckTotals, StoreError>;
        collection_created() -> Result<i64, StoreError>;
        anki_config() -> Result<AnkiConfig, StoreError>;
        deck_presets() -> Result<Vec<DeckPreset>, StoreError>;
        preset_for_deck(deck_id: Id) -> Result<Option<DeckPreset>, StoreError>;
        timing(now_secs: i64) -> Result<Timing, StoreError>;
        max_taken_secs(deck_id: Id) -> Result<u32, StoreError>;
        desired_retention(deck_id: Id) -> Result<Option<f32>, StoreError>;
        initial_ease(deck_id: Id) -> Result<Option<u32>, StoreError>;
        deck_settings(deck_id: Id) -> Result<Option<DeckSettings>, StoreError>;
        filtered_deck(deck_id: Id) -> Result<Option<FilteredDeck>, StoreError>;
        load_balance(deck_id: Id, note_id: Id, timing: &Timing)
            -> Result<Option<LoadBalance>, StoreError>;
        review_count_since(cutoff_ms: i64) -> Result<u32, StoreError>;
        last_review_secs(card_id: Id) -> Result<Option<i64>, StoreError>;
        learn_ahead_secs() -> Result<i64, StoreError>;
        load_balancer_enabled() -> Result<bool, StoreError>;
        fsrs_enabled() -> Result<bool, StoreError>;
        collection_warnings() -> Result<Vec<String>, StoreError>;
        local_utc_offset(now_secs: i64) -> Result<i32, StoreError>;
        exam_plans() -> Result<Vec<ExamPlan>, StoreError>;
        exam_status(now_secs: i64) -> Result<Vec<ExamStatus>, StoreError>;
        exam_preview(plan: &ExamPlan, now_secs: i64)
            -> Result<ExamStatus, StoreError>;
    }

    write_methods! {
        create_deck(name: &str) -> Result<Deck, StoreError>;
        remove_deck(id: Id) -> Result<(), StoreError>;
        rename_deck(id: Id, name: &str) -> Result<Deck, StoreError>;
        write_deck_settings(id: Id, settings: &DeckSettings)
            -> Result<(), StoreError>;
        reschedule_deck(deck_id: Id, settings: &Settings) -> Result<usize, StoreError>;
        ensure_model(kind: StockModelKind) -> Result<NoteModel, StoreError>;
        create_model(model: &NoteModel) -> Result<NoteModel, StoreError>;
        rename_tag(from: &str, to: &str) -> Result<usize, StoreError>;
        remove_tag(tag: &str) -> Result<usize, StoreError>;
        remove_tags(tags: &[String]) -> Result<usize, StoreError>;
        edit_note_tags(note_ids: &[Id], add: &[String], remove: &[String])
            -> Result<usize, StoreError>;
        remove_unused_tags() -> Result<usize, StoreError>;
        register_tag(tag: &str) -> Result<String, StoreError>;
        update_model(model: &NoteModel) -> Result<(), StoreError>;
        remove_model(id: Id) -> Result<(), StoreError>;
        set_rollover(hour: u8) -> Result<(), StoreError>;
        write_preset(preset: &DeckPreset) -> Result<(), StoreError>;
        write_exam_plan(plan: &ExamPlan) -> Result<(), StoreError>;
        delete_exam_plan(deck: Id) -> Result<bool, StoreError>;
        add_note(note: &NewNote) -> Result<Vec<Id>, StoreError>;
        add_note_with_options(note: &NewNote, options: &AddNoteOptions)
            -> Result<Vec<Id>, StoreError>;
        update_note(note: &Note, deck_id: Id) -> Result<(), StoreError>;
        update_note_type(note: &Note) -> Result<Vec<Id>, StoreError>;
        remove_card(id: Id) -> Result<(), StoreError>;
        remove_cards(ids: &[Id]) -> Result<RemovedCards, StoreError>;
        restore_removed(removed: &RemovedCards) -> Result<(), StoreError>;
        apply_review(decision: &ReviewDecision) -> Result<Id, StoreError>;
        update_card(card: &Card, now_secs: i64) -> Result<(), StoreError>;
        bury_cards(ids: &[Id]) -> Result<usize, StoreError>;
        forget_cards(ids: &[Id], reset_counts: bool) -> Result<usize, StoreError>;
        reschedule_cards(ids: &[Id], interval_days: i32) -> Result<usize, StoreError>;
        set_due_cards(ids: &[Id], due_day: i64) -> Result<usize, StoreError>;
        unbury_cards(ids: &[Id]) -> Result<usize, StoreError>;
        suspend_card(card: &Card) -> Result<(), StoreError>;
        bury_card(card: &Card) -> Result<(), StoreError>;
        create_filtered_deck(name: &str, definition: &FilteredDeck, allow_empty: bool)
            -> Result<(Id, usize), StoreError>;
        update_filtered_deck(deck_id: Id, definition: &FilteredDeck, allow_empty: bool)
            -> Result<usize, StoreError>;
        rebuild_filtered_deck(deck_id: Id) -> Result<usize, StoreError>;
        empty_filtered_deck(deck_id: Id) -> Result<usize, StoreError>;
        undo_review(before: &Card, revlog_id: Id) -> Result<bool, StoreError>;
    }

    fn begin_session(&self) -> Result<(), StoreError> {
        if self.session.borrow().is_some() {
            return Ok(());
        }
        let collection = self.open_session()?;
        let _ = self.session.borrow_mut().replace(collection);
        Ok(())
    }

    fn end_session(&self) {
        if let Some(collection) = self.session.borrow_mut().take() {
            self.release_in_background(collection);
        }
    }

    /// Reads the stamp through the session connection when one is active.
    /// Without a session, a fail-fast read keeps the one-second UI poll from
    /// waiting on Anki's exclusive lock.
    ///
    /// # Errors
    ///
    /// Returns an error when the collection cannot be read.
    fn collection_modified(&self) -> Result<i64, StoreError> {
        if let Some(collection) = self.session.borrow_mut().as_mut() {
            return collection.collection_modified();
        }
        if self.create && !self.path.exists() {
            // A fresh install has no collection until something creates it, and
            // the launch read asks for the stamp before anything else.
            self.open().map(drop)?;
        }
        let connection = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(crate::backend)?;
        connection
            .busy_timeout(Duration::ZERO)
            .map_err(crate::backend)?;
        connection
            .query_row("SELECT mod FROM col WHERE id = 1", [], |row| row.get(0))
            .map_err(crate::backend)
    }
}
