//! Deck options form: parsing, validation, and the store writes.

use ranki_model::{DeckSettings, parse_steps};

use ranki_model::Id;

use crate::app::Confirmation;
use crate::app::State as AppState;
use crate::app::ToastKind;

use super::close;

pub(super) fn settings_from_form(
    state: &AppState,
) -> Result<DeckSettings, String> {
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
        learning_steps,
        relearning_steps,
        desired_retention: retention_value(&ui.desired_retention.text)?,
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

pub(super) fn save(state: &mut AppState) {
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
    let retention_changed = (settings.desired_retention
        - state.deck_options.preset.desired_retention)
        .abs()
        > f32::EPSILON;
    close(state);
    state.reload_collection();
    if retention_changed {
        state.confirmation = Some(Confirmation::RescheduleDeck { deck });
    } else {
        state.toast(ToastKind::Success, "Deck options saved");
    }
}

/// Reschedules a deck subtree and reports how many cards changed due.
pub(super) fn reschedule(state: &mut AppState, deck: Id) {
    match state.store.reschedule_deck(deck, &state.options) {
        Ok(0) => {
            state.toast(ToastKind::Success, "No cards needed rescheduling");
        }
        Ok(count) => state
            .toast(ToastKind::Success, format!("Rescheduled {count} cards")),
        Err(error) => state.toast(
            ToastKind::Error,
            format!("Could not reschedule cards: {error}"),
        ),
    }
    state.reload_collection();
}
