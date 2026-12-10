//! Note model actions: listing models and their fields.

use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::store::find_model_named;

pub fn model_names(store: &Collection) -> Result<Value, RpcError> {
    let models = store.models()?;
    Ok(json!(
        models
            .iter()
            .map(|model| model.name.as_str())
            .collect::<Vec<_>>()
    ))
}

pub fn model_field_names(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let requested = param_str(params, "modelName")?;
    let models = store.models()?;
    let model = find_model_named(&models, requested)
        .ok_or_else(|| format!("model not found: {requested}"))?;
    Ok(json!(model.fields))
}
