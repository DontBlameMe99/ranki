//! Collection access and store helpers shared by the command line, MCP, and connect servers.

use ranki_core::FsrsScheduler;
use ranki_math::FieldError;
use ranki_model::Deck;
use ranki_model::DeckSettings;
use ranki_model::Id;
use ranki_model::NoteModel;
use ranki_model::Rating;
use ranki_model::ReviewDecision;
use ranki_model::StockModelKind;
use ranki_model::Store;
use ranki_model::config::MAX_LIMIT;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;
use std::env;
use std::fs;
use std::path::Path;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::cli::ModelRef;
use crate::config;

pub fn open_existing(path: &Path) -> CliResult<Collection> {
    Collection::open(path).map_err(|error| {
        CliError::Message(format!(
            "cannot open collection {}: {error}",
            path.display()
        ))
    })
}

pub fn open_existing_read_only(path: &Path) -> CliResult<Collection> {
    Collection::open_read_only(path).map_err(|error| {
        CliError::Message(format!(
            "cannot open collection {}: {error}",
            path.display()
        ))
    })
}

pub fn open_or_create(path: &Path) -> CliResult<Collection> {
    if path.exists() {
        return open_existing(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut collection = Collection::create(path)?;
    config::apply_defaults(&mut collection, &config::load().defaults)?;
    Ok(collection)
}

fn unix_i64(value: u128) -> CliResult<i64> {
    i64::try_from(value)
        .map_err(|_| CliError::Message("timestamp too large".into()))
}

pub fn now_secs() -> CliResult<i64> {
    let pinned = env::var("RANKI_DEV_NOW_SECS")
        .ok()
        .and_then(|value| value.parse::<i64>().ok());
    if let Some(seconds) = pinned {
        return Ok(seconds);
    }
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| CliError::Message(error.to_string()))?;
    unix_i64(duration.as_secs().into())
}

pub fn find_deck_named<'a>(decks: &'a [Deck], name: &str) -> Option<&'a Deck> {
    decks
        .iter()
        .find(|deck| deck.name.eq_ignore_ascii_case(name))
}

pub fn find_deck_by_id(decks: &[Deck], id: Id) -> Option<&Deck> {
    decks.iter().find(|deck| deck.id == id)
}

pub fn find_model_named<'a>(
    models: &'a [NoteModel],
    name: &str,
) -> Option<&'a NoteModel> {
    models
        .iter()
        .find(|model| model.name.eq_ignore_ascii_case(name))
}

pub fn find_model_by_id(models: &[NoteModel], id: Id) -> Option<&NoteModel> {
    models.iter().find(|model| model.id == id)
}

pub fn deck_by_id(collection: &Collection, id: Id) -> CliResult<Deck> {
    find_deck_by_id(&collection.deck_list()?, id)
        .cloned()
        .ok_or_else(|| CliError::Message(format!("deck not found: {id}")))
}

pub fn model_by_id(collection: &Collection, id: Id) -> CliResult<NoteModel> {
    find_model_by_id(&collection.models()?, id)
        .cloned()
        .ok_or_else(|| CliError::Message(format!("model not found: {id}")))
}

/// Resolves a command line deck reference. An id that names no deck subtree
/// falls back to a deck whose name is the original argument text.
pub fn resolve_deck_ref(
    collection: &Collection,
    deck: &DeckRef,
) -> CliResult<Id> {
    let decks = collection.deck_list()?;
    let id = match deck {
        DeckRef::Id(id, _) => *id,
        DeckRef::Name(name) => find_deck_named(&decks, name)
            .map(|entry| entry.id)
            .ok_or_else(|| {
                CliError::Message(format!("deck not found: {deck}"))
            })?,
    };
    if !collection.deck_subtree(id)?.is_empty() {
        return Ok(id);
    }
    if let DeckRef::Id(_, original) = deck
        && let Some(entry) = find_deck_named(&decks, original)
    {
        return Ok(entry.id);
    }
    Err(match deck {
        DeckRef::Id(id, _) => CliError::Message(format!("deck {id} not found")),
        DeckRef::Name(_) => {
            CliError::Message(format!("deck not found: {deck}"))
        }
    })
}

pub fn resolve_model_name(
    collection: &mut Collection,
    name: &str,
    ensure_stock: bool,
) -> CliResult<Id> {
    let models = collection.models()?;
    if let Some(model) = find_model_named(&models, name) {
        return Ok(model.id);
    }
    if ensure_stock {
        let kind = StockModelKind::from_name(name).ok_or_else(|| {
            CliError::Message(format!("unknown note type: {name}"))
        })?;
        return Ok(collection.ensure_model(kind)?.id);
    }
    Err(CliError::Message(format!("unknown note type: {name}")))
}

pub fn resolve_model_ref(
    collection: &mut Collection,
    model: &ModelRef,
    ensure_stock: bool,
) -> CliResult<Id> {
    match model {
        ModelRef::Id(id) => Ok(*id),
        ModelRef::Name(name) => {
            resolve_model_name(collection, name, ensure_stock)
        }
    }
}

pub fn validate_first_field(fields: &[String]) -> Result<(), String> {
    if fields.first().is_none_or(|first| first.trim().is_empty()) {
        return Err(String::from("first field must not be empty"));
    }
    Ok(())
}

/// Checks replacement fields against a model. A partial edit may omit fields
/// entirely, in which case only a supplied first field is checked.
pub fn validate_note_fields(
    model: &NoteModel,
    fields: &[String],
    partial: bool,
) -> Result<(), String> {
    if (!partial || !fields.is_empty()) && fields.len() != model.fields.len() {
        return Err(format!(
            "{} fields for {}; expected {} in order: {}",
            fields.len(),
            model.name,
            model.fields.len(),
            model.fields.join(", ")
        ));
    }
    if partial && fields.first().is_some_and(|field| field.trim().is_empty()) {
        return Err(String::from("first field must not be empty"));
    }
    Ok(())
}

pub fn check_expected_modified(
    modified: i64,
    expected: Option<i64>,
) -> Result<(), String> {
    if expected.is_some_and(|value| value != modified) {
        return Err(String::from("note changed; read it again"));
    }
    Ok(())
}

pub fn math_error_value(errors: &[FieldError]) -> Value {
    json!({
        "error": "invalid math",
        "fields": errors
            .iter()
            .map(|error| json!({"field": error.field, "message": &error.message}))
            .collect::<Vec<_>>()
    })
}

pub fn math_error_message(errors: &[FieldError]) -> String {
    let messages = errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    format!("invalid math: {messages}")
}

pub fn validate_daily_limit(limit: u32) -> Result<u32, String> {
    if limit > MAX_LIMIT {
        return Err(format!("limit must be between 0 and {MAX_LIMIT}"));
    }
    Ok(limit)
}

pub fn validate_rollover(hour: u8) -> Result<u8, String> {
    if hour > 23 {
        return Err(String::from("rollover hour must be between 0 and 23"));
    }
    Ok(hour)
}

pub fn get_deck_limits(
    collection: &Collection,
    deck_id: Id,
) -> CliResult<DeckSettings> {
    Ok(collection.deck_settings(deck_id)?.unwrap_or_default())
}

#[expect(
    clippy::too_many_arguments,
    reason = "updating limits takes the deck and both optional limits"
)]
pub fn update_deck_limits(
    collection: &mut Collection,
    deck_id: Id,
    new_limit: Option<u32>,
    reviews_limit: Option<u32>,
) -> CliResult<DeckSettings> {
    let mut settings = get_deck_limits(collection, deck_id)?;
    if let Some(limit) = new_limit {
        settings.new_per_day = limit;
    }
    if let Some(limit) = reviews_limit {
        settings.reviews_per_day = limit;
    }
    if new_limit.is_some() || reviews_limit.is_some() {
        collection.write_deck_settings(deck_id, &settings)?;
    }
    Ok(settings)
}

pub fn get_rollover(collection: &Collection) -> CliResult<u8> {
    Ok(collection.anki_config()?.rollover)
}

pub fn set_rollover(collection: &mut Collection, hour: u8) -> CliResult<u8> {
    let valid = validate_rollover(hour).map_err(CliError::Message)?;
    collection.set_rollover(valid)?;
    get_rollover(collection)
}

/// The queue a card returns to when it is unsuspended.
pub const fn restored_queue(
    card: &ranki_model::Card,
) -> ranki_model::CardQueue {
    match card.card_type {
        ranki_model::CardType::New => ranki_model::CardQueue::New,
        ranki_model::CardType::Learning | ranki_model::CardType::Relearning => {
            if ranki_model::Timing::is_unix_due(card.due) {
                ranki_model::CardQueue::Learning
            } else {
                ranki_model::CardQueue::DayLearning
            }
        }
        ranki_model::CardType::Review => ranki_model::CardQueue::Review,
    }
}
#[expect(
    clippy::too_many_arguments,
    reason = "the shared answer helper needs store, card, rating, time, and scheduler"
)]
pub fn answer_card<S: Store>(
    store: &mut S,
    card_id: Id,
    rating: Rating,
    now: i64,
    scheduler: &FsrsScheduler,
    answer_ms: u32,
) -> CliResult<ReviewDecision> {
    let card = store.card(card_id)?.ok_or_else(|| {
        CliError::Message(format!("card not found: {card_id}"))
    })?;
    let timing = store.timing(now)?;
    let last_review_secs = store.last_review_secs(card_id)?;
    let deck_scheduler =
        ranki_core::scheduler_for_card(scheduler, store, &card, &timing);
    let decision = deck_scheduler
        .schedule_timed(&card, rating, &timing, last_review_secs, answer_ms)
        .ok_or_else(|| {
            CliError::Message(format!("card {card_id} is not due"))
        })?;
    store.apply_review(&decision)?;
    Ok(decision)
}
