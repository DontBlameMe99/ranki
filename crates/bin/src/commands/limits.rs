//! Daily new and review limits, and the hour a new Anki day starts.

use ranki_storage::Collection;
use serde_json::json;

use crate::CliResult;
use crate::cli::DeckRef;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::deck_by_id;
use crate::store::get_rollover;
use crate::store::resolve_deck_ref;
use crate::store::set_rollover;
use crate::store::update_deck_limits;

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
    let deck_id = resolve_deck_ref(collection, deck)?;
    let settings = update_deck_limits(collection, deck_id, new, reviews)?;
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
    let hour = match set {
        Some(hour) => set_rollover(collection, hour)?,
        None => get_rollover(collection)?,
    };
    if json {
        return write_json(&json!({"rollover": hour}));
    }
    write_line(format_args!("rollover\t{hour}"))
}
