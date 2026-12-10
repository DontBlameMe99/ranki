//! Collection access and store helpers shared by the command line, MCP, and connect servers.

use ranki_core::FsrsScheduler;
use ranki_model::Id;
use ranki_model::Rating;
use ranki_model::ReviewDecision;
use ranki_model::Store;
use ranki_storage::Collection;
use std::env;
use std::fs;
use std::path::Path;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use crate::CliError;
use crate::CliResult;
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
