use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use ranki_model::{Deck, NoteModel, Store};
use ranki_storage::ReopeningCollection;
use rune::Waker;

use super::collection::current_stamp;
use super::{State, ToastKind};
use crate::decks;

struct Load {
    decks: Vec<Deck>,
    models: Vec<NoteModel>,
    counts: decks::Counts,
    modified: i64,
}

type Slot = Arc<Mutex<Option<Result<Load, String>>>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Loaded,
    Owed,
    Reading,
}

#[derive(Default)]
pub struct StartupLoad {
    phase: Phase,
    slot: Slot,
}

impl StartupLoad {
    pub fn deferred() -> Self {
        Self {
            phase: Phase::Owed,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn pending(&self) -> bool {
        !matches!(self.phase, Phase::Loaded)
    }
}

pub fn start(state: &mut State, waker: Waker) {
    if state.startup_load.phase != Phase::Owed {
        return;
    }
    state.startup_load.phase = Phase::Reading;
    let collection = state.options.paths.collection.clone();
    let now = super::now_secs();
    let slot = Arc::clone(&state.startup_load.slot);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-startup"))
        .spawn(move || {
            let store = launch_store(&collection);
            let result = read(&store, now);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            waker();
        });
    if spawned.is_err() {
        read_now(state);
    }
}

fn launch_store(collection: &Path) -> ReopeningCollection {
    ReopeningCollection::creating(collection)
}

fn read_now(state: &mut State) {
    let now = super::now_secs();
    let store = launch_store(&state.options.paths.collection);
    let result = read(&store, now);
    adopt(state, result);
}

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
        Ok(load) if load.modified != current_stamp(state) => {
            state.reload_collection();
            decks::refresh(state);
        }
        Ok(load) => {
            state.decks = load.decks;
            state.models = load.models;
            state.collection_modified = load.modified;
            state.collection_checked_at = state.clock + 1.0;
            decks::apply(state, load.counts);
            state.statistics.mark_stale();
            state.browse.mark_stale();
            state.settings.loaded = false;
        }
        Err(error) => state.toast(ToastKind::Error, error),
    }
}
