//! Daily new and review limits, and the hour a new Anki day starts.

use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::decks::deck_by_id;
use crate::commands::decks::resolve_deck;
use crate::output::write_json;
use crate::output::write_line;

/// Prints a deck's limits, writing the ones the caller named first.
#[expect(
    clippy::too_many_arguments,
    reason = "the two limits and the deck are independent switches"
)]
pub fn deck_limits(
    collection: &mut Collection,
    deck: &DeckRef,
    new: Option<u32>,
    reviews: Option<u32>,
    json: bool,
) -> CliResult<()> {
    let deck_id = resolve_deck(collection, deck)?;
    let mut settings = collection.deck_settings(deck_id)?.unwrap_or_default();
    if let Some(limit) = new {
        settings.new_per_day = limit;
    }
    if let Some(limit) = reviews {
        settings.reviews_per_day = limit;
    }
    if new.is_some() || reviews.is_some() {
        collection.write_deck_settings(deck_id, &settings)?;
    }
    if json {
        return write_json(&json!({
            "deck": deck_id,
            "name": deck_by_id(collection, deck_id)?.name,
            "new_per_day": settings.new_per_day,
            "reviews_per_day": settings.reviews_per_day,
        }));
    }
    write_line(format_args!("new_per_day\t{}", settings.new_per_day))?;
    write_line(format_args!(
        "reviews_per_day\t{}",
        settings.reviews_per_day
    ))
}

/// Prints the rollover hour, writing the one the caller passed first.
pub fn rollover(
    collection: &mut Collection,
    set: Option<u8>,
    json: bool,
) -> CliResult<()> {
    if let Some(hour) = set {
        collection.set_rollover(hour)?;
    }
    let hour = collection.anki_config()?.rollover;
    if json {
        return write_json(&json!({"rollover": hour}));
    }
    write_line(format_args!("rollover\t{hour}"))
}
