//! Note model actions: listing models and their fields.

use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::connect::params::find_model;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;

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
    let model = find_model(&models, requested)
        .ok_or_else(|| format!("model not found: {requested}"))?;
    Ok(json!(model.fields))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;

    #[test]
    fn model_names_are_returned() {
        let (_dir, mut store) = fixture();
        assert_eq!(
            call(&mut store, "modelNames", json!({})),
            json!([
                "Basic",
                "Basic (and reversed card)",
                "Basic (optional reversed card)",
                "Basic (type in the answer)",
                "Cloze",
                "Image Occlusion",
            ])
        );
    }

    #[test]
    fn model_field_names_follow_field_order() {
        let (_dir, mut store) = fixture();
        assert_eq!(
            call(&mut store, "modelFieldNames", json!({"modelName": "basic"})),
            json!(["Front", "Back"])
        );
    }
}
