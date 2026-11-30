//! Note type tool: installed models and available stock models.

use ranki_model::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::views::ModelList;
use crate::mcp::views::model_view;

pub(super) fn list_models(
    server: &RankiMcp,
) -> Result<Json<ModelList>, ToolError> {
    let models = server.store()?.models()?;
    Ok(Json(ModelList {
        models: models.iter().map(model_view).collect(),
        stock_models: ranki_model::stock_models()
            .iter()
            .map(model_view)
            .collect(),
    }))
}
