use ranki_core::Store;
use ranki_model::Settings;

use std::{collections::HashSet, sync::Arc};

use crate::app::{self, Startup, State, View};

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
    pub fn new(store: Box<dyn Store>, settings: &Settings) -> Self {
        let mut store = store;
        let roots = (0..DECK_PARENTS)
            .map(|index| format!("Bench {index}"))
            .collect::<Vec<_>>();
        for root in &roots {
            let _ = store.create_deck(root);
        }
        let children = roots.iter().flat_map(|root| {
            (0..DECK_CHILDREN).map(move |index| format!("{root}::Deck {index}"))
        });
        for child in children {
            let _ = store.create_deck(&child);
        }
        let mut local_settings = settings.clone();
        local_settings.reduce_motion = Some(true);
        let mut state = State::launch(Startup::new(
            store,
            local_settings,
            Arc::new(|_| Ok(())),
        ));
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
