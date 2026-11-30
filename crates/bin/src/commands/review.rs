//! Answering due cards with the scheduler.

use ranki_core::FsrsScheduler;
use ranki_model::Id;
use ranki_model::Rating;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliResult;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::answer_card;
use crate::store::now_secs;

#[expect(
    clippy::too_many_arguments,
    reason = "answering needs the store, card, rating, scheduler, and output mode"
)]
pub fn print_answer(
    collection: &mut Collection,
    card_id: Id,
    rating: Rating,
    scheduler: &FsrsScheduler,
    json: bool,
) -> CliResult<()> {
    let decision =
        answer_card(collection, card_id, rating, now_secs()?, scheduler, 0)?;
    if json {
        return write_json(&json!({
            "card_id": card_id,
            "due": decision.card.due,
            "interval": decision.revlog.interval,
            "factor": decision.card.factor,
            "ease": decision.revlog.ease
        }));
    }
    write_line(format_args!("{}\t{}", card_id, decision.card.due))
}
