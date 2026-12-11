//! Deck options dialog: daily limits, learning steps and FSRS retention.

mod chart;
mod save;
mod view;

use crate::app::now_secs;
use ranki_core::{
    CardMemory, FsrsParams, FsrsPreset, card_memories, clamp_desired_retention,
    estimated_reviews,
};
use ranki_model::{Id, Timing, format_steps};
use rune::{Cx, El, TextEdit};

use crate::{app::State as AppState, components, theme::Style};

/// Open dialog state. Closed while `deck` is `None`.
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
    /// FSRS state of the deck's cards, read when the dialog opens.
    pub memory: Vec<CardMemory>,
    /// Weights and maximum interval the estimate runs with.
    pub params: FsrsParams,
    pub preset: FsrsPreset,
}

impl State {
    /// Retention the form asks for, once the field parses.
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

    /// Reviews the deck's cards need on each of the next `days` days.
    pub fn estimate(&self, days: usize) -> Vec<usize> {
        estimated_reviews(
            &self.memory,
            self.retention(),
            &self.params,
            self.preset.maximum_interval,
            days,
        )
    }
}

/// Anki day boundaries for the wall clock, for the estimate's elapsed days.
fn timing(state: &AppState) -> Timing {
    let now = now_secs();
    state.store.timing(now).unwrap_or_else(|_| {
        Timing::v1(now, state.store.collection_created().unwrap_or(now))
    })
}

/// Opens the dialog for one deck, seeded from its stored settings.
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
}

/// The dialog, mounted above the shell, or `None` while closed.
#[expect(
    clippy::needless_pass_by_ref_mut,
    reason = "the module contract receives the view context"
)]
pub fn dialog(state: &AppState, cx: &mut Cx<AppState>) -> Option<El> {
    let _deck = state.deck_options.deck?;
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) =
        components::dialog_size(state, cx, 480.0, 752.0);
    let title = format!("Options: {}", state.deck_options.name);

    let body = view::body(&state.deck_options, &kit, colors, width);
    let dialog = components::Modal::new(
        "deck-options",
        title,
        width,
        height,
        body,
        close,
    )
    .keys(|app, event, _tx| {
        components::escape_enter(app, event, close, save::save)
    })
    .footer(view::footer(style))
    .error(state.deck_options.error.clone())
    .inset_if_mobile(mobile);
    Some(dialog.build(style, &kit))
}

pub const fn close(state: &mut AppState) {
    state.deck_options.deck = None;
}

/// Reschedules a deck subtree after a retention change.
pub fn reschedule(state: &mut AppState, deck: Id) {
    save::reschedule(state, deck);
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, StockModelKind, Store};

    use super::open;
    use super::save::save;
    use crate::app::Confirmation;
    use crate::app::{Launch, State};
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
        let mut state = State::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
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
                .iter()
                .any(|toast| toast.text == "Deck options saved")
        );
        let settings = state
            .store
            .deck_settings(deck)
            .expect("settings")
            .expect("deck settings");
        assert_eq!(settings.new_per_day, 12);
    }

    #[test]
    fn retention_change_offers_rescheduling() {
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
                .iter()
                .any(|toast| toast.text == "No cards needed rescheduling")
        );
    }
}
