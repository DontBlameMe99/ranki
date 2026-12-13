use ranki_model::{Settings, Store};

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use crate::app::{self, Launch, State, View};

use crate::decks;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchKey {
    Space,
}

const DECK_PARENTS: usize = 10;
const DECK_CHILDREN: usize = 10;

pub struct BenchApp {
    runtime: rune::Runtime<State>,
    roots: Vec<String>,
}

impl BenchApp {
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
            shared_update: None,
        });
        let mut expanded = HashSet::new();
        for root in &roots {
            expanded.insert(root.clone());
        }
        state.expanded = expanded;
        state.view = View::Decks;
        let runtime = rune::Runtime::new(
            state,
            app::view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        );
        Self { runtime, roots }
    }

    pub fn reset(&mut self) {
        let roots = self.roots.clone();
        self.runtime.update(|state, _| {
            state.view = View::Decks;
            state.expanded = roots.into_iter().collect();
            state.decks_ui.reflow();
            decks::refresh(state);
        });
    }

    pub fn frame(&mut self, _key: Option<BenchKey>) {
        self.runtime.frame(1.0 / 60.0);
    }
}
