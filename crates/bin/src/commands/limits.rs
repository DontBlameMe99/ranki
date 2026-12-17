use ranki_model::Store;
use serde_json::json;

use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::StoreContext;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::deck_by_id;
use crate::store::get_deck_limits;
use crate::store::get_rollover;
use crate::store::set_rollover;
use crate::store::update_deck_limits;

#[derive(Debug, clap::Args)]
pub struct DeckLimitsArgs {
    #[arg(value_name = "ID_OR_NAME")]
    pub deck: DeckRef,
    /// New cards per day, 0 to 9999.
    #[arg(long, value_name = "N", value_parser = crate::cli::parse_daily_limit)]
    pub new: Option<u32>,
    /// Reviews per day, 0 to 9999.
    #[arg(long, value_name = "N", value_parser = crate::cli::parse_daily_limit)]
    pub reviews: Option<u32>,
}

impl DeckLimitsArgs {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let deck_id = ctx.resolve_deck(&self.deck)?;
        let mut settings = get_deck_limits(ctx.collection, deck_id)?;
        if update_deck_limits(&mut settings, self.new, self.reviews) {
            ctx.collection.write_deck_settings(deck_id, &settings)?;
        }
        if matches!(ctx.output, OutputFormat::Json) {
            return write_json(&json!({
                "deck": deck_id,
                "name": deck_by_id(ctx.collection, deck_id)?.name,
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
}

#[derive(Debug, clap::Args)]
pub struct RolloverArgs {
    /// Hour from 0 to 23; omit to print the current hour.
    #[arg(long, value_name = "HOUR", value_parser = crate::cli::parse_rollover)]
    pub set: Option<u8>,
}

impl RolloverArgs {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let hour = match self.set {
            Some(hour) => set_rollover(ctx.collection, hour)?,
            None => get_rollover(ctx.collection)?,
        };
        if matches!(ctx.output, OutputFormat::Json) {
            return write_json(&json!({"rollover": hour}));
        }
        write_line(format_args!("rollover\t{hour}"))
    }
}
