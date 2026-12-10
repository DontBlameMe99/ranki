//! Parameter access and name lookups shared by the action handlers.

use ranki_model::Id;
use serde_json::Value;

use crate::connect::rpc::RpcError;

pub fn member<'a>(value: &'a Value, key: &str) -> Result<&'a Value, RpcError> {
    Ok(value
        .get(key)
        .ok_or_else(|| format!("missing parameter: {key}"))?)
}

pub fn param_str<'a>(
    params: &'a Value,
    key: &str,
) -> Result<&'a str, RpcError> {
    Ok(member(params, key)?
        .as_str()
        .ok_or_else(|| format!("invalid parameter: {key}"))?)
}

pub fn param_ids(params: &Value, key: &str) -> Result<Vec<Id>, RpcError> {
    let values = member(params, key)?
        .as_array()
        .ok_or_else(|| format!("invalid parameter: {key}"))?;
    values
        .iter()
        .map(|value| {
            value.as_i64().ok_or_else(|| {
                RpcError::from(format!("invalid card id: {value}"))
            })
        })
        .collect()
}
