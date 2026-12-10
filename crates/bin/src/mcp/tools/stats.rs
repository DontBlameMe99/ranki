//! Deck statistics tool.

use ranki_model::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::StatsInput;
use crate::mcp::inputs::now_or_default;
use crate::mcp::inputs::validate_deck_id;
use crate::mcp::views::StatsResult;

pub(super) fn stats(
    server: &RankiMcp,
    input: &StatsInput,
) -> Result<Json<StatsResult>, ToolError> {
    let now = now_or_default(input.now_secs)?;
    let store = server.store();
    if let Some(id) = input.deck_id {
        validate_deck_id(&store, id)?;
    }
    let stats = store.stats(input.deck_id, now)?;
    Ok(Json(StatsResult {
        stats: stats.into(),
    }))
}
