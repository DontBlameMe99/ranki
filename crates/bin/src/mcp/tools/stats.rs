use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::StatsInput;
use crate::mcp::inputs::now_or_default;
use crate::mcp::inputs::validate_deck_id;
use crate::mcp::views::StatsResult;

impl RankiMcp {
    pub(super) fn stats_data(
        &self,
        input: &StatsInput,
    ) -> Result<Json<StatsResult>, ToolError> {
        let now = now_or_default(input.now_secs)?;
        let store = self.store()?;
        if let Some(id) = input.deck_id {
            validate_deck_id(&store, id)?;
        }
        let stats = store.capped_stats(input.deck_id, now)?;
        Ok(Json(StatsResult {
            stats: stats.into(),
        }))
    }
}
