use ranki_core::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::SetRolloverInput;
use crate::mcp::inputs::require_confirm;
use crate::mcp::inputs::validate_rollover;
use crate::mcp::views::RolloverView;
use crate::store::get_rollover as stored_rollover;

impl RankiMcp {
    pub(super) fn get_rollover_data(
        &self,
    ) -> Result<Json<RolloverView>, ToolError> {
        let store = self.store()?;
        Ok(Json(RolloverView {
            hour: stored_rollover(&store)?,
        }))
    }

    pub(super) fn set_rollover_data(
        &self,
        input: &SetRolloverInput,
    ) -> Result<Json<RolloverView>, ToolError> {
        require_confirm(input.confirm)?;
        let mut store = self.store()?;
        store.set_rollover(validate_rollover(input.hour)?)?;
        Ok(Json(RolloverView {
            hour: stored_rollover(&store)?,
        }))
    }
}
