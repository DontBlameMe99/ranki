//! Deck options dialog: daily limits, learning steps and FSRS retention.

use ranki_model::{DeckSettings, Id, format_steps, parse_steps};
use rune::{
    Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, row, text,
};
use rune_kit::{self as kit, ScrollBar};

use crate::{
    app::{State as AppState, ToastKind},
    components::{self, ButtonTone},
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
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .radius(24.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .on_key_preview(key_preview)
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
                .child(body(&state.deck_options, &kit, colors)),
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
        panel = panel.mb(theme::MOBILE_NAV_HEIGHT);
    }
    panel = panel.child(footer(style, width < 420.0));

    let backdrop = components::modal_scrim("deck-options-backdrop", colors);
    Some(components::modal_layer(
        "deck-options-layer",
        backdrop,
        panel,
    ))
}

fn body(ui: &State, kit: &kit::Kit, colors: theme::Palette) -> El {
    col()
        .key("deck-options-scroll")
        .w_full()
        .min_h(0.0)
        .gap(theme::SPACE_RELATED)
        .child(section(colors, "Daily limits"))
        .child(daily_fields(kit, ui))
        .child(
            kit::Checkbox::new(ui.ignore_review_limit)
                .label("New cards ignore review limit")
                .on_toggle(|app: &mut AppState| {
                    let options = &mut app.deck_options;
                    options.ignore_review_limit = !options.ignore_review_limit;
                })
                .build(kit)
                .key("deck-options-ignore"),
        )
        .child(section(colors, "Learning steps"))
        .child(learning_fields(kit, ui))
        .child(section(colors, "FSRS"))
        .child(fsrs_fields(kit, ui))
}

fn daily_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "New cards/day",
            &ui.new_per_day,
            "20",
            |app: &mut AppState| &mut app.deck_options.new_per_day,
        ))
        .child(labeled_field(
            kit,
            "Reviews/day",
            &ui.reviews_per_day,
            "200",
            |app: &mut AppState| &mut app.deck_options.reviews_per_day,
        ))
        .child(labeled_field(
            kit,
            "New cards/day this deck only",
            &ui.new_limit,
            "Preset",
            |app: &mut AppState| &mut app.deck_options.new_limit,
        ))
        .child(labeled_field(
            kit,
            "Reviews/day this deck only",
            &ui.review_limit,
            "Preset",
            |app: &mut AppState| &mut app.deck_options.review_limit,
        ))
}

fn learning_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "Learning steps",
            &ui.learning_steps,
            "1m 10m",
            |app: &mut AppState| &mut app.deck_options.learning_steps,
        ))
        .child(labeled_field(
            kit,
            "Relearning steps",
            &ui.relearning_steps,
            "10m",
            |app: &mut AppState| &mut app.deck_options.relearning_steps,
        ))
}

fn fsrs_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "Desired retention (preset)",
            &ui.desired_retention,
            "0.9",
            |app: &mut AppState| &mut app.deck_options.desired_retention,
        ))
        .child(labeled_field(
            kit,
            "Desired retention (this deck only)",
            &ui.desired_retention_override,
            "Preset",
            |app: &mut AppState| {
                &mut app.deck_options.desired_retention_override
            },
        ))
}

fn footer(style: Style, narrow: bool) -> El {
    let copy = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "deck-options-copy",
        "Copy preset for this deck",
        None,
    )
    .on_press_tx(|app: &mut AppState, _tx: &mut Tx| copy_preset(app));
    let cancel = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "deck-options-cancel",
        "Cancel",
        None,
    )
    .on_press_tx(|app: &mut AppState, _tx: &mut Tx| close(app));
    let save = components::dialog_button(
        style,
        ButtonTone::Primary,
        "deck-options-save",
        "Save",
        None,
    )
    .on_press_tx(|app: &mut AppState, _tx: &mut Tx| save(app));
    if narrow {
        col()
            .w_full()
            .gap(theme::SPACE_RELATED)
            .child(row().justify_end().child(copy))
            .child(
                row()
                    .justify_end()
                    .gap(theme::SPACE_RELATED)
                    .child(cancel)
                    .child(save),
            )
    } else {
        row()
            .w_full()
            .flex_wrap()
            .justify_end()
            .gap(theme::SPACE_RELATED)
            .child(copy)
            .child(cancel)
            .child(save)
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only dialog keys are consumed; every other key continues"
)]
fn key_preview(app: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            close(app);
            true
        }
        Key::Enter => {
            save(app);
            true
        }
        _ => false,
    }
}

fn section(colors: theme::Palette, label: &'static str) -> El {
    text(label)
        .font(TextStyle::new(13.0, 700.0))
        .color(colors.mauve)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one field needs a label, value, placeholder and state accessor"
)]
fn labeled_field<F>(
    kit: &kit::Kit,
    label: &'static str,
    edit: &TextEdit,
    placeholder: &'static str,
    access: F,
) -> El
where
    F: for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
{
    kit::Field::new()
        .label(label)
        .control(
            kit::TextInput::new(edit)
                .label(label)
                .placeholder(placeholder)
                .width(None)
                .on_edit(access)
                .build(kit),
        )
        .build(kit)
}

const fn close(state: &mut AppState) {
    state.deck_options.deck = None;
}

fn settings_from_form(state: &AppState) -> Result<DeckSettings, String> {
    let ui = &state.deck_options;
    let learning_steps = parse_steps(&ui.learning_steps.text);
    let relearning_steps = parse_steps(&ui.relearning_steps.text);
    if learning_steps.is_empty() || relearning_steps.is_empty() {
        return Err(String::from(
            "Add at least one learning and one relearning step",
        ));
    }
    Ok(DeckSettings {
        new_per_day: required_limit(&ui.new_per_day.text)?,
        reviews_per_day: required_limit(&ui.reviews_per_day.text)?,
        new_limit: optional_limit(&ui.new_limit.text)?,
        review_limit: optional_limit(&ui.review_limit.text)?,
        learning_steps,
        relearning_steps,
        desired_retention: retention_value(&ui.desired_retention.text)?,
        desired_retention_override: optional_retention(
            &ui.desired_retention_override.text,
        )?,
        new_cards_ignore_review_limit: ui.ignore_review_limit,
    })
}

fn optional_limit(text: &str) -> Result<Option<u32>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value = trimmed
        .parse::<u32>()
        .map_err(|_| String::from("Use a whole number from 0 to 9999"))?;
    if value > 9999 {
        return Err(String::from("Use a whole number from 0 to 9999"));
    }
    Ok(Some(value))
}

fn required_limit(text: &str) -> Result<u32, String> {
    optional_limit(text)?
        .ok_or_else(|| String::from("Enter a limit from 0 to 9999"))
}

fn retention_value(text: &str) -> Result<f32, String> {
    let error =
        || String::from("Desired retention must be between 0.7 and 0.99");
    let value = text.trim().parse::<f32>().map_err(|_| error())?;
    if !(0.7..=0.99).contains(&value) {
        return Err(error());
    }
    Ok(value)
}

fn optional_retention(text: &str) -> Result<Option<f32>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    retention_value(trimmed).map(Some)
}

fn save(state: &mut AppState) {
    let Some(deck) = state.deck_options.deck else {
        return;
    };
    let settings = match settings_from_form(state) {
        Ok(settings) => settings,
        Err(error) => {
            state.deck_options.error = Some(error);
            return;
        }
    };
    if let Err(error) = state.store.write_deck_settings(deck, &settings) {
        state.deck_options.error =
            Some(format!("Could not save options: {error}"));
        return;
    }
    close(state);
    state.reload_collection();
    state.toast(ToastKind::Success, "Deck options saved");
}

fn copy_preset(state: &mut AppState) {
    let Some(deck) = state.deck_options.deck else {
        return;
    };
    let settings = match settings_from_form(state) {
        Ok(settings) => settings,
        Err(error) => {
            state.deck_options.error = Some(error);
            return;
        }
    };
    if let Err(error) = state.store.make_deck_preset_exclusive(deck) {
        state.deck_options.error =
            Some(format!("Could not copy preset: {error}"));
        return;
    }
    if let Err(error) = state.store.write_deck_settings(deck, &settings) {
        state.deck_options.error =
            Some(format!("Could not save options: {error}"));
        return;
    }
    close(state);
    state.reload_collection();
    open(state, deck);
    state.toast(ToastKind::Success, "Preset copied for this deck");
}

#[cfg(test)]
mod tests {
    use crate::decks;
    use std::sync::{Arc, Mutex};

    use ranki_model::{NewNote, StockModelKind, Store};
    use rune::{Env, Runtime};

    use super::{copy_preset, open, save};
    use crate::app::{Launch, State, view as app_view};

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

    #[test]
    fn dialog_fits_above_the_mobile_nav_with_a_two_row_footer() {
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
        let copy = by_key("deck-options-copy");
        let cancel = by_key("deck-options-cancel");
        let save = by_key("deck-options-save");
        assert!(modal.rect[1] + modal.rect[3] <= nav.rect[1]);
        assert!(copy.rect[1] + copy.rect[3] <= cancel.rect[1]);
        assert_eq!(cancel.rect[1], save.rect[1]);
        assert!(save.rect[0] + save.rect[2] <= modal.rect[0] + modal.rect[2]);
    }
}
