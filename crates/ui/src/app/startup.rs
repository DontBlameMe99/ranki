//! The collection data the deck screen draws, read after the window opens.
//!
//! A window that read the collection before its first frame would show nothing
//! until SQLite answered, and a large collection or a slow disk answers late.
//! [`State::launch_loading`] starts the window with an empty deck list instead,
//! [`start`] reads the same data on its own connection, and the first frame
//! that polls adopts it.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use ranki_model::{Deck, NoteModel, Store};
use ranki_storage::ReopeningCollection;
use rune::Waker;

use super::collection::current_stamp;
use super::{State, ToastKind};
use crate::decks;

/// Everything the deck screen needs from the collection.
struct Load {
    decks: Vec<Deck>,
    models: Vec<NoteModel>,
    counts: decks::Counts,
    modified: i64,
}

type Slot = Arc<Mutex<Option<Result<Load, String>>>>;

/// How far the launch got with reading the collection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// The launch read the collection before the first frame.
    #[default]
    Loaded,
    /// The launch left the read to [`start`], which has not run yet.
    Owed,
    /// The read is on its own thread.
    Reading,
}

/// The startup read of decks, note models, and counts.
#[derive(Default)]
pub struct StartupLoad {
    phase: Phase,
    slot: Slot,
}

impl StartupLoad {
    /// The load a window that draws its decks on the first frame starts from.
    pub fn deferred() -> Self {
        Self {
            phase: Phase::Owed,
            ..Self::default()
        }
    }

    /// Whether the deck screen still waits for the collection.
    #[must_use]
    pub const fn pending(&self) -> bool {
        !matches!(self.phase, Phase::Loaded)
    }
}

/// Reads the data on a fresh connection, so the window never waits for it.
pub fn start(state: &mut State, waker: Waker) {
    if state.startup_load.phase != Phase::Owed {
        return;
    }
    state.startup_load.phase = Phase::Reading;
    let collection = state.options.paths.collection.clone();
    let now = decks::unix_now();
    let slot = Arc::clone(&state.startup_load.slot);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-startup"))
        .spawn(move || {
            // A fresh install has no collection yet: the launch read creates
            // it here, on this thread, rather than before the window opened.
            let store = launch_store(&collection);
            let result = read(&store, now);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            waker();
        });
    if spawned.is_err() {
        read_now(state);
    }
}

/// The store the launch read opens. Unlike the window's own store, it creates
/// the collection a fresh install lacks.
fn launch_store(collection: &Path) -> ReopeningCollection {
    ReopeningCollection::creating(collection)
}

/// A read on a thread that cannot start runs on this one, through the same
/// store, so a fresh install still gets its collection.
fn read_now(state: &mut State) {
    let now = decks::unix_now();
    let store = launch_store(&state.options.paths.collection);
    let result = read(&store, now);
    adopt(state, result);
}

/// Commits a finished background read. Returns whether the window changed.
pub fn poll(state: &mut State) -> bool {
    let received = state
        .startup_load
        .slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(result) = received else {
        return false;
    };
    adopt(state, result);
    true
}

fn read(store: &dyn Store, now: i64) -> Result<Load, String> {
    // The stamp comes first: a collection that moves while the rest is read
    // leaves a stamp the adoption can compare against.
    let modified = store
        .collection_modified()
        .map_err(|error| error.to_string())?;
    let decks = store.decks().map_err(|error| error.to_string())?;
    let models = store.models().map_err(|error| error.to_string())?;
    let counts = decks::Counts::read(store, &decks, now);
    Ok(Load {
        decks,
        models,
        counts,
        modified,
    })
}

fn adopt(state: &mut State, result: Result<Load, String>) {
    state.startup_load.phase = Phase::Loaded;
    match result {
        // A startup sync can download a collection while the read is in
        // flight, so a read the collection moved under is dropped and the
        // window's own store answers instead.
        Ok(load) if load.modified != current_stamp(state) => {
            state.reload_collection();
            decks::refresh(state);
        }
        Ok(load) => {
            state.decks = load.decks;
            state.models = load.models;
            state.collection_modified = load.modified;
            state.collection_checked_at = state.clock + 1.0;
            state.stale_external = false;
            decks::apply(state, load.counts);
            state.statistics.mark_stale();
            state.browse.mark_stale();
            state.settings.loaded = false;
        }
        // Without decks the deck screen offers to create one, which is what a
        // collection that cannot be read deserves.
        Err(error) => state.toast(ToastKind::Error, error),
    }
}

#[cfg(test)]
mod tests {
    use super::launch_store;
    use ranki_model::Store;

    /// A fresh install has no collection, and the launch read is what creates
    /// one. The window's own store never does.
    #[test]
    fn the_launch_read_creates_the_collection_a_first_launch_lacks() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("collection.anki2");
        let decks = launch_store(&path).decks().expect("the launch read");
        assert!(path.exists(), "the launch read created the collection");
        assert!(
            decks.iter().any(|deck| deck.name == "Default"),
            "the created collection has its default deck"
        );
    }
}
