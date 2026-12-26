mod chart;
pub mod save;
mod view;

use crate::app::now_secs;
use ranki_core::{
    CardMemory, EstimateInput, FsrsParams, FsrsPreset, ReviewEstimator,
    card_memories, clamp_desired_retention,
};
use ranki_model::{CardQueue, Id, Timing, format_steps};
use rune::{Cx, El, TextEdit};

use crate::{app::State as AppState, components, theme::Style};

#[derive(Default)]
pub struct State {
    pub deck: Option<Id>,
    name: String,
    pub new_per_day: TextEdit,
    pub reviews_per_day: TextEdit,
    pub learning_steps: TextEdit,
    pub relearning_steps: TextEdit,
    pub desired_retention: TextEdit,
    pub error: Option<String>,
    pub memory: Vec<CardMemory>,
    pub new_cards: usize,
    pub params: FsrsParams,
    pub preset: FsrsPreset,
}

impl State {
    pub fn retention(&self) -> f32 {
        self.desired_retention
            .text
            .trim()
            .parse::<f32>()
            .map_or_else(
                |_| clamp_desired_retention(self.preset.desired_retention),
                clamp_desired_retention,
            )
    }

    pub fn new_limit(&self) -> usize {
        self.new_per_day
            .text
            .trim()
            .parse::<usize>()
            .unwrap_or_default()
    }

    pub fn estimate(&self, days: usize) -> Vec<usize> {
        ReviewEstimator::new(
            &self.params,
            self.retention(),
            self.preset.maximum_interval,
        )
        .estimated_due(
            EstimateInput {
                cards: &self.memory,
                new_cards: self.new_cards,
                new_per_day: self.new_limit(),
            },
            days,
        )
    }
}

fn timing(state: &AppState) -> Timing {
    let now = now_secs();
    state.store.timing(now).unwrap_or_else(|_| {
        Timing::v1(now, state.store.collection_created().unwrap_or(now))
    })
}

pub fn open(state: &mut AppState, deck: Id) {
    let Ok(Some(settings)) = state.store.deck_settings(deck) else {
        return;
    };
    let name = state
        .decks
        .iter()
        .find(|item| item.id == deck)
        .map_or_else(|| String::from("Deck"), |item| item.name.clone());
    let cards = state.store.deck_cards(deck).unwrap_or_default();
    let fsrs = state.store.deck_fsrs_config(deck).unwrap_or(None);
    let timing = timing(state);
    let ui = &mut state.deck_options;
    ui.deck = Some(deck);
    ui.name = name;
    ui.new_per_day = TextEdit::new(settings.new_per_day.to_string());
    ui.reviews_per_day = TextEdit::new(settings.reviews_per_day.to_string());
    ui.learning_steps = TextEdit::new(format_steps(&settings.learning_steps));
    ui.relearning_steps =
        TextEdit::new(format_steps(&settings.relearning_steps));
    ui.desired_retention =
        TextEdit::new(settings.desired_retention.to_string());
    ui.error = None;
    ui.params = fsrs
        .as_ref()
        .and_then(|config| FsrsParams::from_slice(&config.params))
        .unwrap_or_default();
    ui.preset = fsrs.as_ref().map_or_else(
        || FsrsPreset {
            desired_retention: settings.desired_retention,
            ..FsrsPreset::default()
        },
        |config| FsrsPreset {
            desired_retention: settings.desired_retention,
            maximum_interval: config.maximum_interval,
            ..FsrsPreset::default()
        },
    );
    ui.memory = card_memories(&cards, &timing);
    ui.new_cards = cards
        .iter()
        .filter(|card| card.queue == CardQueue::New)
        .count();
}

pub fn dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    let Some(_deck) = state.deck_options.deck else {
        return;
    };
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) = components::dialog_size(
        state,
        cx,
        components::DialogBounds {
            max_width: 480.0,
            max_height: 752.0,
        },
    );
    let title = format!("Options: {}", state.deck_options.name);

    let body = view::DeckOptionsView {
        ui: &state.deck_options,
        kit: &kit,
        colors,
        width,
    }
    .build();
    let dialog = components::Modal::new("deck-options", title, close)
        .size(width, height)
        .body(body)
        .keys(|app, event, _tx| {
            components::DialogKeys::new(close, save::save).handle(app, event)
        })
        .footer(view::footer(style))
        .error(state.deck_options.error.clone())
        .inset_if_mobile(mobile);
    layer.extend(dialog.build(style, &kit));
}

pub const fn close(state: &mut AppState) {
    state.deck_options.deck = None;
}

pub fn reschedule(state: &mut AppState, deck: Id) {
    save::reschedule(state, deck);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ranki_core::Store;
    use ranki_model::{NewNote, StockModelKind};

    use super::open;
    use super::save::save;
    use crate::app::Confirmation;
    use crate::app::{Startup, State};
    use crate::browse::Queue;

    fn seeded() -> (tempfile::TempDir, State, ranki_model::Id) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Seeded").expect("deck");
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec!["Question?".to_owned(), "Answer!".to_owned()],
            tags: Vec::new(),
        };
        store.add_note(&note).expect("note");
        let mut state = State::launch(Startup::new(
            Box::new(store),
            crate::Options::default(),
            Arc::new(|_| Ok(())),
        ));
        state.browse.queue = Queue::inline();
        (dir, state, deck.id)
    }

    #[test]
    fn save_validates_then_writes_deck_settings() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.new_per_day = rune::TextEdit::new("12");
        save(&mut state);

        assert_eq!(state.deck_options.deck, None);
        assert!(
            state
                .toasts
                .entries()
                .iter()
                .any(|toast| toast.options.text == "Deck options saved")
        );
        let settings = state
            .store
            .deck_settings(deck)
            .expect("settings")
            .expect("deck settings");
        assert_eq!(settings.new_per_day, 12);
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.desired_retention = rune::TextEdit::new("0.95");
        save(&mut state);
        assert_eq!(
            state.confirmation,
            Some(Confirmation::RescheduleDeck { deck })
        );
        super::reschedule(&mut state, deck);
        assert!(
            state
                .toasts
                .entries()
                .iter()
                .any(|toast| toast.options.text
                    == "No cards needed rescheduling")
        );
    }

    #[test]
    fn estimate_includes_new_cards_at_their_daily_limit() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.new_per_day = rune::TextEdit::new("1");
        let counts = state.deck_options.estimate(4);
        assert_eq!(counts[0], 1, "today introduces the new card");
        assert_eq!(
            counts.iter().sum::<usize>(),
            2,
            "the card and its first review appear in the window"
        );
    }
}
