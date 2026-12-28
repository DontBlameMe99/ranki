use ranki_core::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::views::ModelList;
use crate::mcp::views::model_view;

impl RankiMcp {
    pub(super) fn list_models_data(
        &self,
    ) -> Result<Json<ModelList>, ToolError> {
        let models = self.store()?.models()?;
        Ok(Json(ModelList {
            models: models.iter().map(model_view).collect(),
            stock_models: ranki_model::stock_models()
                .iter()
                .map(model_view)
                .collect(),
        }))
    }
}
