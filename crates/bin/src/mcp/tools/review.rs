//! Review tool: answering a card and recording the review.

use ranki_model::Rating;
use ranki_model::Store;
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
use crate::store;

pub(super) fn answer_card(
    server: &RankiMcp,
    input: AnswerCardInput,
) -> Result<Json<ReviewResult>, ToolError> {
    require_confirm(input.confirm)?;
    let answer_ms = u32::try_from(input.elapsed_ms).map_err(|_| {
        invalid(format!("elapsed_ms must be at most {MAX_ELAPSED_MS}"))
    })?;
    let now = now_or_default(input.now_secs)?;
    let mut store = server.store()?;
    if store.card(input.card_id)?.is_none() {
        return Err(ranki_model::StoreError::NotFound(format!(
            "card {}",
            input.card_id
        ))
        .into());
    }
    let decision = store::answer_card(
        &mut *store,
        input.card_id,
        Rating::from(input.rating),
        now,
        &server.scheduler,
        answer_ms,
    )?;
    Ok(Json(ReviewResult {
        card: card_view(&decision.card),
        revlog: revlog_view(&decision.revlog),
    }))
}
