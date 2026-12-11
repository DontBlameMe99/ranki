//! Collection-wide tools: the hour a new Anki day starts.

use ranki_model::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::SetRolloverInput;
use crate::mcp::inputs::require_confirm;
use crate::mcp::inputs::validate_rollover;
use crate::mcp::views::RolloverView;
use crate::store::get_rollover as stored_rollover;

pub(super) fn get_rollover(
    server: &RankiMcp,
) -> Result<Json<RolloverView>, ToolError> {
    let store = server.store();
    Ok(Json(RolloverView {
        hour: stored_rollover(&store)?,
    }))
}

pub(super) fn set_rollover(
    server: &RankiMcp,
    input: &SetRolloverInput,
) -> Result<Json<RolloverView>, ToolError> {
    require_confirm(input.confirm)?;
    let mut store = server.store();
    store.set_rollover(validate_rollover(input.hour)?)?;
    Ok(Json(RolloverView {
        hour: stored_rollover(&store)?,
    }))
}
