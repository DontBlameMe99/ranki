use std::collections::HashMap;

use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::PageRequest;
use serde_json::json;

use crate::CliResult;
use crate::commands::StoreContext;
use crate::output::FieldDetails;
use crate::output::OutputFormat;
use crate::output::card_json;
use crate::output::field_details;
use crate::output::print_fields;
use crate::output::write_json;
use crate::output::write_line;

#[derive(Debug, clap::Args)]
pub struct SearchArgs {
    /// Supports `deck:`, `tag:`, `note:`, `is:`, `prop:due`, `prop:ivl`,
    /// `prop:reps`, `prop:lapses`, `prop:secs`, `added:`, `edited:`,
    /// `rated:`, `cid:`, `nid:`, field searches, quoted text, `*`, `OR`,
    /// `-` negation, and parentheses.
    ///
    /// Prints one card id per line in search order. Use `--limit` and
    /// `--offset` to page through results, and `--long` to include fields.
    #[arg(allow_hyphen_values = true)]
    pub query: String,
    /// Maximum number of cards to return when paging.
    #[arg(long, value_name = "N", value_parser = crate::cli::parse_limit)]
    pub limit: Option<usize>,
    /// Number of matching cards to skip.
    #[arg(long, value_name = "N")]
    pub offset: Option<usize>,
    /// Include each card's note fields.
    #[arg(long)]
    pub long: bool,
}

impl SearchArgs {
    pub fn run(self, ctx: &StoreContext<'_>) -> CliResult<()> {
        let ids = match (self.limit, self.offset) {
            (None, None) => ctx.collection.find_cards(&self.query)?,
            _ => ctx.collection.find_cards_page(
                &self.query,
                PageRequest::new(
                    self.limit.unwrap_or(20),
                    self.offset.unwrap_or(0),
                ),
            )?,
        };
        let details = if self.long {
            Some(field_details(ctx.collection, &ids)?)
        } else {
            None
        };
        if matches!(ctx.output, OutputFormat::Json) {
            let rows = search_rows(&ids, details.as_ref());
            return write_json(&json!({"cards": rows}));
        }
        for id in &ids {
            write_line(format_args!("{id}"))?;
            print_fields(details.as_ref().and_then(|all| all.get(id)))?;
        }
        Ok(())
    }
}

fn search_rows(
    ids: &[Id],
    details: Option<&HashMap<Id, FieldDetails>>,
) -> Vec<serde_json::Value> {
    ids.iter()
        .map(|id| card_json(*id, None, details.and_then(|all| all.get(id))))
        .collect()
}
