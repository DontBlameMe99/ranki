//! Per-deck card counts.

use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliResult;
use crate::cli::DeckRef;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::now_secs;
use crate::store::resolve_deck_ref;

pub fn print_stats(
    collection: &Collection,
    deck: Option<&DeckRef>,
    json: bool,
) -> CliResult<()> {
    let deck_id = deck
        .map(|selected| resolve_deck_ref(collection, selected))
        .transpose()?;
    let stats = collection.stats(deck_id, now_secs()?)?;
    if json {
        return write_json(&json!({
            "new": stats.new_cards,
            "learning": stats.learning_cards,
            "review": stats.review_cards,
            "total": stats.total_cards
        }));
    }
    write_line(format_args!(
        "new={} learning={} review={} total={}",
        stats.new_cards,
        stats.learning_cards,
        stats.review_cards,
        stats.total_cards
    ))
}
