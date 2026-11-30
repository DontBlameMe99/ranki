//! Deck options dialog: daily limits, learning steps and FSRS retention.

mod save;
mod view;

use ranki_model::{Id, format_steps};
use rune::{Cx, El, ScrollSpec, TextEdit, TextStyle, col, text};
use rune_kit::ScrollBar;

use crate::{
    app::State as AppState,
    components,
    theme::{self, Style},
};

/// Open dialog state. Closed while `deck` is `None`.
#[derive(Default)]
pub struct State {
    pub deck: Option<Id>,
    name: String,
    pub new_per_day: TextEdit,
    pub reviews_per_day: TextEdit,
    pub new_limit: TextEdit,
    pub review_limit: TextEdit,
    pub learning_steps: TextEdit,
    pub relearning_steps: TextEdit,
    pub desired_retention: TextEdit,
    pub desired_retention_override: TextEdit,
    pub ignore_review_limit: bool,
    pub error: Option<String>,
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
    let ui = &mut state.deck_options;
    ui.deck = Some(deck);
    ui.name = name;
    ui.new_per_day = TextEdit::new(settings.new_per_day.to_string());
    ui.reviews_per_day = TextEdit::new(settings.reviews_per_day.to_string());
    ui.new_limit = TextEdit::new(
        settings
            .new_limit
            .map_or_else(String::new, |value| value.to_string()),
    );
    ui.review_limit = TextEdit::new(
        settings
            .review_limit
            .map_or_else(String::new, |value| value.to_string()),
    );
    ui.learning_steps = TextEdit::new(format_steps(&settings.learning_steps));
    ui.relearning_steps =
        TextEdit::new(format_steps(&settings.relearning_steps));
    ui.desired_retention =
        TextEdit::new(settings.desired_retention.to_string());
    ui.desired_retention_override = TextEdit::new(
        settings
            .desired_retention_override
            .map_or_else(String::new, |value| value.to_string()),
    );
    ui.ignore_review_limit = settings.new_cards_ignore_review_limit;
    ui.error = None;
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
    let width = (state.width - 32.0).clamp(0.0, 480.0);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0).clamp(0.0, 752.0);
    let title = format!("Options: {}", state.deck_options.name);

    let mut panel = col()
        .key("deck-options-modal")
        .role("dialog")
        .label(title.clone())
        .w(width)
        .h(height)
        .min_w(0.0)
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .radius(24.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .on_key_preview(view::key_preview)
        .modal(true, close)
        .child(
            text(title)
                .font(TextStyle::new(20.0, 700.0))
                .color(colors.text),
        )
        .child(ScrollBar::scroll_bar(
            col()
                .key("deck-options-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec::default())
                .child(view::body(&state.deck_options, &kit, colors)),
            &kit,
        ));
    if let Some(error) = &state.deck_options.error {
        panel = panel.child(
            text(error.clone())
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.red),
        );
    }
    panel = panel.child(view::footer(style));

    let backdrop = components::modal_scrim("deck-options-backdrop", colors);
    Some(components::modal_layer(
        "deck-options-layer",
        backdrop,
        panel,
    ))
}

pub const fn close(state: &mut AppState) {
    state.deck_options.deck = None;
}

#[cfg(test)]
mod tests {
    use crate::decks;
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, StockModelKind, Store};

    use super::open;
    use super::save::{copy_preset, save};
    use crate::app::{Launch, State};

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
        });
        decks::refresh(&mut state);
        (dir, state, deck.id)
    }

    #[test]
    fn opening_seeds_the_form_from_the_store() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        let ui = &state.deck_options;
        assert_eq!(ui.deck, Some(deck));
        assert_eq!(ui.name, "Seeded");
        assert_eq!(ui.new_per_day.text, "20");
        assert_eq!(ui.reviews_per_day.text, "200");
        assert_eq!(ui.learning_steps.text, "1m 10m");
        assert_eq!(ui.relearning_steps.text, "10m");
        assert_eq!(ui.desired_retention.text, "0.9");
        assert_eq!(ui.new_limit.text, "");
        assert_eq!(ui.desired_retention_override.text, "");
    }

    #[test]
    fn save_validates_then_writes_deck_settings() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.new_per_day = rune::TextEdit::new("12");
        state.deck_options.new_limit = rune::TextEdit::new("7");
        state.deck_options.ignore_review_limit = true;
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
        assert_eq!(settings.new_limit, Some(7));
        assert!(settings.new_cards_ignore_review_limit);
    }

    #[test]
    fn copy_creates_an_exclusive_preset_and_reopens() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.review_limit = rune::TextEdit::new("33");
        copy_preset(&mut state);

        assert_eq!(state.deck_options.deck, Some(deck));
        assert_eq!(state.deck_options.review_limit.text, "33");
        assert!(
            state
                .toasts
                .iter()
                .any(|toast| toast.text == "Preset copied for this deck")
        );
        let settings = state
            .store
            .deck_settings(deck)
            .expect("settings")
            .expect("deck settings");
        assert_eq!(settings.review_limit, Some(33));
    }

    #[test]
    fn invalid_input_keeps_the_dialog_open_with_an_error() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.desired_retention = rune::TextEdit::new("0.5");
        save(&mut state);

        assert_eq!(state.deck_options.deck, Some(deck));
        assert_eq!(
            state.deck_options.error.as_deref(),
            Some("Desired retention must be between 0.7 and 0.99")
        );
    }
}
