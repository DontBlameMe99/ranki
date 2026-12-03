//! Deck options dialog: daily limits, learning steps and FSRS retention.

mod chart;
mod save;
mod view;

use std::time::{SystemTime, UNIX_EPOCH};

use crate::theme::Pad;
use crate::theme::Space;
use ranki_core::{
    CardMemory, FsrsParams, FsrsPreset, card_memories, clamp_desired_retention,
    estimated_reviews,
};
use ranki_model::{Id, Timing, format_steps};
use rune::{Cx, El, ScrollSpec, TextEdit, TextStyle, col, text};
use rune_kit::ScrollBar;

use crate::{
    app::State as AppState,
    components,
    theme::{self, Bordered, Rounding, Style},
};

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
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        });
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
    let width = (state.width - 32.0).clamp(0.0, 480.0);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let mobile = theme::is_mobile_width(state.width);
    let reserved = if mobile {
        theme::MOBILE_NAV_HEIGHT
    } else {
        0.0
    };
    let height = (viewport - 32.0 - reserved).clamp(0.0, 752.0);
    let title = format!("Options: {}", state.deck_options.name);

    let mut panel = col()
        .key("deck-options-modal")
        .role("dialog")
        .label(title.clone())
        .w(width)
        .h(height)
        .min_w(0.0)
        .gap_by(Space::GROUP)
        .pad(Space::SECTION)
        .rounded(Rounding::Sheet)
        .fill(colors.mantle)
        .rim(colors.surface0)
        .on_key_preview(view::key_preview)
        .modal(true, close)
        .child(components::modal_header(colors, title, close))
        .child(ScrollBar::scroll_bar(
            col()
                .key("deck-options-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec::default())
                .child(view::body(&state.deck_options, &kit, colors, width)),
            &kit,
        ));
    if let Some(error) = &state.deck_options.error {
        panel = panel.child(
            text(error.clone())
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.red),
        );
    }
    if mobile {
        panel = panel.margin_b(Space::nearest(theme::MOBILE_NAV_HEIGHT));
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
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, StockModelKind, Store};
    use rune::{Env, Runtime};

    use super::chart::DAYS;
    use super::open;
    use super::save::save;
    use crate::app::{Launch, State, view as app_view};

    fn is_estimate_bar(element: &rune::ElementInfo) -> bool {
        element
            .key
            .as_deref()
            .is_some_and(|key| key.starts_with("deck-options-estimate-bar-"))
    }

    fn studied(count: usize) -> Vec<ranki_core::CardMemory> {
        vec![
            ranki_core::CardMemory {
                stability: 12.0,
                difficulty: 5.0,
                elapsed_days: 0,
            };
            count
        ]
    }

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
        let state = State::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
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
    fn save_gives_the_deck_its_own_preset() {
        let (_dir, mut state, deck) = seeded();
        let other = state.store.create_deck("Other").expect("other deck");
        let before = state
            .store
            .deck_settings(other.id)
            .expect("other settings")
            .expect("found");
        let mut default = state
            .store
            .deck_presets()
            .expect("presets")
            .into_iter()
            .find(|preset| preset.id == 1)
            .expect("default preset");
        default.fsrs_params_6 = vec![100.0; 19];
        state.store.write_preset(&default).expect("write params");

        open(&mut state, deck);
        state.deck_options.desired_retention = rune::TextEdit::new("0.95");
        save(&mut state);

        assert_eq!(
            state.store.deck_settings(other.id).expect("other settings"),
            Some(before)
        );
        let private = state
            .store
            .deck_presets()
            .expect("presets")
            .into_iter()
            .find(|preset| preset.name == "Seeded options")
            .expect("private preset");
        assert!((private.desired_retention - 0.95).abs() < 0.001);
        assert_eq!(private.fsrs_params_6, vec![100.0; 19]);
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

    #[test]
    fn dialog_fits_above_the_mobile_nav_and_saves_from_one_row() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.width = 320.0;
        state.height = 568.0;
        let mut rt =
            Runtime::new(state, app_view, (320.0, 568.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(0.0);
        rt.frame(0.0);
        let by_key = |key: &str| {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .expect("element")
        };
        let modal = by_key("deck-options-modal");
        let nav = by_key("mobile-nav");
        let close = by_key("modal-close");
        let save = by_key("deck-options-save");
        assert_eq!(close.help.as_deref(), Some("Close"));
        assert!(modal.rect[1] + modal.rect[3] <= nav.rect[1]);
        assert!(close.rect[1] + close.rect[3] <= save.rect[1]);
        assert!(save.rect[0] + save.rect[2] <= modal.rect[0] + modal.rect[2]);
    }

    #[test]
    fn opening_reads_the_fsrs_state_of_the_deck() {
        let (_dir, mut state, deck) = seeded();
        let card_id = state
            .store
            .find_cards("deck:Seeded")
            .expect("cards")
            .first()
            .copied()
            .expect("card");
        let mut card = state.store.card(card_id).expect("read").expect("card");
        card.data = String::from(r#"{"s":12.0,"d":5.0,"lrt":1698272000}"#);
        state
            .store
            .update_card(&card, card.modified)
            .expect("update");

        open(&mut state, deck);
        let memory = &state.deck_options.memory;
        assert_eq!(memory.len(), 1);
        assert_eq!(memory.first().map(|card| card.stability), Some(12.0));
    }

    #[test]
    fn estimate_follows_the_retention_field() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.memory = studied(8);
        state.deck_options.desired_retention = rune::TextEdit::new("0.8");
        let loose: usize = state.deck_options.estimate(DAYS).iter().sum();
        state.deck_options.desired_retention = rune::TextEdit::new("0.95");
        let strict: usize = state.deck_options.estimate(DAYS).iter().sum();
        assert!(strict > loose, "{strict} reviews against {loose}");
    }

    #[test]
    fn estimate_falls_back_when_the_retention_does_not_parse() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.desired_retention = rune::TextEdit::new("0.85");
        save(&mut state);
        open(&mut state, deck);
        state.deck_options.desired_retention = rune::TextEdit::new("");
        assert!((state.deck_options.retention() - 0.85).abs() < 0.001);
        state.deck_options.desired_retention = rune::TextEdit::new("0.5");
        assert!((state.deck_options.retention() - 0.7).abs() < 0.001);
    }

    #[test]
    fn the_estimate_chart_lays_out_every_day() {
        let (_dir, mut state, deck) = seeded();
        open(&mut state, deck);
        state.deck_options.memory = studied(24);
        state.width = 390.0;
        state.height = 844.0;
        let mut rt =
            Runtime::new(state, app_view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(0.0);
        rt.frame(0.0);
        let elements = rt.elements();
        let modal = elements
            .iter()
            .find(|element| {
                element.key.as_deref() == Some("deck-options-modal")
            })
            .expect("modal");
        let bars: Vec<_> = elements
            .iter()
            .filter(|element| is_estimate_bar(element))
            .collect();
        assert_eq!(bars.len(), DAYS);
        for bar in bars {
            assert!(bar.rect[2] > 0.0 && bar.rect[3] > 0.0);
            assert!(bar.rect[0] >= modal.rect[0]);
            assert!(bar.rect[0] + bar.rect[2] <= modal.rect[0] + modal.rect[2]);
        }
    }
}
