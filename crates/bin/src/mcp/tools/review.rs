use ranki_core::Store;
use ranki_model::Rating;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::error::invalid;
use crate::mcp::inputs::AnswerCardInput;
use crate::mcp::inputs::MAX_ELAPSED_MS;
use crate::mcp::inputs::now_or_default;
use crate::mcp::inputs::require_confirm;
use crate::mcp::views::ReviewResult;
use crate::mcp::views::card_view;
use crate::mcp::views::revlog_view;
use crate::store::CardAnswer;

impl RankiMcp {
    pub(super) fn answer_card_data(
        &self,
        input: AnswerCardInput,
    ) -> Result<Json<ReviewResult>, ToolError> {
        require_confirm(input.confirm)?;
        let answer_ms = u32::try_from(input.elapsed_ms).map_err(|_| {
            invalid(format!("elapsed_ms must be at most {MAX_ELAPSED_MS}"))
        })?;
        let now = now_or_default(input.now_secs)?;
        let mut store = self.store()?;
        if store.card(input.card_id)?.is_none() {
            return Err(ranki_model::StoreError::NotFound(format!(
                "card {}",
                input.card_id
            ))
            .into());
        }
        let decision = CardAnswer {
            card_id: input.card_id,
            rating: Rating::from(input.rating),
            now,
            answer_ms,
        }
        .submit(&mut *store, &self.scheduler)?;
        Ok(Json(ReviewResult {
            card: card_view(&decision.card),
            revlog: revlog_view(&decision.revlog),
        }))
    }
}
