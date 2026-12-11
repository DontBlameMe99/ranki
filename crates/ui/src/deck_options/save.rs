//! Deck options form: parsing, validation, and the store writes.

use ranki_model::{DeckSettings, Id, parse_steps};

use crate::app::State as AppState;
use crate::app::ToastKind;
use crate::browse::{Outcome, queue_write};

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
    let retention_changed = (settings.desired_retention
        - state.deck_options.preset.desired_retention)
        .abs()
        > f32::EPSILON;
    close(state);
    queue_write(state, move |store| {
        match store.write_deck_settings(deck, &settings) {
            Ok(()) => Outcome {
                reschedule: retention_changed.then_some(deck),
                toast: (!retention_changed).then(|| {
                    (ToastKind::Success, String::from("Deck options saved"))
                }),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("save options"),
                ..Outcome::default()
            },
        }
    });
}

/// Reschedules a deck subtree and reports how many cards changed due.
pub(super) fn reschedule(state: &mut AppState, deck: Id) {
    let options = state.options.clone();
    queue_write(state, move |store| {
        match store.reschedule_deck(deck, &options) {
            Ok(0) => Outcome {
                toast: Some((
                    ToastKind::Success,
                    String::from("No cards needed rescheduling"),
                )),
                ..Outcome::default()
            },
            Ok(count) => Outcome {
                toast: Some((
                    ToastKind::Success,
                    format!("Rescheduled {count} cards"),
                )),
                ..Outcome::default()
            },
            Err(error) => Outcome {
                error: Some(error),
                failed: Some("reschedule cards"),
                ..Outcome::default()
            },
        }
    });
}
