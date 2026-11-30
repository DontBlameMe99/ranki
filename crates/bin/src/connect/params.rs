//! Parameter access and name lookups shared by the action handlers.

use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::NoteModel;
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

pub fn find_deck<'a>(decks: &'a [Deck], name: &str) -> Option<&'a Deck> {
    decks
        .iter()
        .find(|deck| deck.name.eq_ignore_ascii_case(name))
}

pub fn find_model<'a>(
    models: &'a [NoteModel],
    name: &str,
) -> Option<&'a NoteModel> {
    models
        .iter()
        .find(|model| model.name.eq_ignore_ascii_case(name))
}
