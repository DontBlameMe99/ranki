use ranki_model::Id;
use ranki_model::Rating;
use serde_json::json;

use crate::CliResult;
use crate::commands::StoreContext;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::CardAnswer;
use crate::store::now_secs;

#[derive(Debug, clap::Args)]
pub struct AnswerArgs {
    /// Card id to answer.
    pub card_id: Id,
    /// Rating as 1-4 or again, hard, good, easy.
    #[arg(value_parser = crate::cli::parse_rating)]
    pub rating: Rating,
}

impl AnswerArgs {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let decision = CardAnswer {
            card_id: self.card_id,
            rating: self.rating,
            now: now_secs()?,
            answer_ms: 0,
        }
        .submit(ctx.collection, ctx.scheduler)?;
        if matches!(ctx.output, OutputFormat::Json) {
            return write_json(&json!({
                "card_id": self.card_id,
                "due": decision.card.due,
                "interval": decision.revlog.interval,
                "factor": decision.card.factor,
                "ease": decision.revlog.ease
            }));
        }
        write_line(format_args!("{}\t{}", self.card_id, decision.card.due))
    }
}
