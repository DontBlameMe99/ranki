//! Headless frame benchmark for the performance gate.

use ranki_model::{Settings, Store};

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use crate::app::{self, Launch, State, View};

use crate::decks;
/// Key the benchmark injects into a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchKey {
    Space,
}

/// Deck tree the deck view work covers: roots times children.
const DECK_PARENTS: usize = 10;
const DECK_CHILDREN: usize = 10;

/// One screen pass without a window: the same view function the window draws,
/// laid out and committed by Rune's runtime, with a fixed clock.
pub struct BenchApp {
    runtime: rune::Runtime<State>,
    roots: Vec<String>,
}

impl BenchApp {
    /// Opens the store the window would use and seeds its deck set.
    #[must_use]
    #[expect(
        clippy::excessive_nesting,
        reason = "seeding roots and their children is a nested loop"
    )]
    pub fn new(store: Box<dyn Store>, settings: &Settings) -> Self {
        let mut store = store;
        let roots = (0..DECK_PARENTS)
            .map(|index| format!("Bench {index}"))
            .collect::<Vec<_>>();
        for root in &roots {
            let _ = store.create_deck(root);
            for index in 0..DECK_CHILDREN {
                let _ = store.create_deck(&format!("{root}::Deck {index}"));
            }
        }
        let mut local_settings = settings.clone();
        local_settings.reduce_motion = Some(true);
        let mut state = State::launch(Launch {
            store,
            options: local_settings,
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        let mut expanded = HashSet::new();
        for root in &roots {
            expanded.insert(root.clone());
        }
        state.expanded = expanded;
        state.view = View::Decks;
        decks::refresh(&mut state);
        let runtime = rune::Runtime::new(
            state,
            app::view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        );
        Self { runtime, roots }
    }

    /// Restarts the measured scene.
    pub fn reset(&mut self) {
        let roots = self.roots.clone();
        self.runtime.update(|state, _| {
            state.view = View::Decks;
            state.expanded = roots.into_iter().collect();
            decks::refresh(state);
        });
    }

    /// Runs the work of one frame. A key is applied first.
    #[expect(
        clippy::excessive_nesting,
        reason = "a key press is applied inside the frame's update callback"
    )]
    pub fn frame(&mut self, key: Option<BenchKey>) {
        if key.is_some() {
            self.runtime.update(|state, tx| {
                app::dispatch(state, app::UiAction::Space, tx);
            });
        }
        self.runtime.frame(1.0 / 60.0);
    }
}
