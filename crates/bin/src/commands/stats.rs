use serde_json::json;

use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::StoreContext;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::now_secs;

pub fn print_stats(
    ctx: &StoreContext<'_>,
    deck: Option<&DeckRef>,
) -> CliResult<()> {
    let deck_id = deck
        .map(|selected| ctx.resolve_deck(selected))
        .transpose()?;
    let stats = ctx.collection.capped_stats(deck_id, now_secs()?)?;
    if matches!(ctx.output, OutputFormat::Json) {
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
