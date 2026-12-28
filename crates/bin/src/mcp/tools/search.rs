use ranki_storage::PageRequest;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::FindCardsInput;
use crate::mcp::inputs::validate_limit;
use crate::mcp::inputs::validate_query;
use crate::mcp::views::CardIds;

impl RankiMcp {
    pub(super) fn find_cards_data(
        &self,
        input: &FindCardsInput,
    ) -> Result<Json<CardIds>, ToolError> {
        validate_query(&input.query)?;
        let limit = validate_limit(input.limit)?;
        let offset = input.offset;
        let store = self.store()?;
        let mut found = store.find_cards_page(
            &input.query,
            PageRequest::new(limit.saturating_add(1), offset),
        )?;
        let has_more = found.len() > limit;
        found.truncate(limit);
        Ok(Json(CardIds {
            ids: found,
            next_offset: has_more.then_some(offset.saturating_add(limit)),
            has_more,
        }))
    }
}
