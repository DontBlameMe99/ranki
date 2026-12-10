//! Deck actions: listing, creating, renaming, and deleting decks.

use ranki_model::Id;
use ranki_model::Store;
use ranki_model::config::MAX_LIMIT;
use ranki_storage::Collection;
use ranki_storage::DeckPreset;
use serde_json::Value;
use serde_json::json;

use crate::connect::params::find_deck;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::error::ErrorCode;
use crate::error::InterfaceError;

pub fn deck_names(store: &Collection) -> Result<Value, RpcError> {
    let decks = store.decks()?;
    Ok(json!(
        decks
            .iter()
            .map(|deck| deck.name.as_str())
            .collect::<Vec<_>>()
    ))
}

pub fn create_deck(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let name = param_str(params, "deck")?;
    Ok(json!(store.create_deck(name)?.id))
}

fn required_string<'a>(
    params: &'a Value,
    key: &str,
) -> Result<&'a str, RpcError> {
    let value = params.get(key).ok_or_else(|| {
        InterfaceError::new(
            ErrorCode::InvalidData,
            format!("missing parameter: {key}"),
        )
    })?;
    value.as_str().ok_or_else(|| {
        InterfaceError::new(
            ErrorCode::InvalidData,
            format!("invalid parameter: {key}"),
        )
        .into()
    })
}

fn deck_id_param(store: &Collection, params: &Value) -> Result<Id, RpcError> {
    if let Some(id) = params.get("id").and_then(Value::as_i64) {
        return Ok(id);
    }
    let name = required_string(params, "deck")?;
    let decks = store.decks()?;
    let deck = find_deck(&decks, name).ok_or_else(|| {
        ranki_model::StoreError::NotFound(format!("deck not found: {name}"))
    })?;
    Ok(deck.id)
}

pub fn rename_deck(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let id = deck_id_param(store, params)?;
    let new_name = required_string(params, "newName")?;
    store.rename_deck(id, new_name)?;
    Ok(Value::Null)
}

pub fn delete_deck(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let id = deck_id_param(store, params)?;
    store.remove_deck(id)?;
    Ok(Value::Null)
}

/// Resolves a deck config request by id or by name.
///
/// `decks()` hides an empty Default deck, and its config is still reachable, so
/// this reads the full deck list.
fn deck_config_target(
    store: &Collection,
    params: &Value,
) -> Result<Id, RpcError> {
    if let Some(id) = params.get("id").and_then(Value::as_i64) {
        return Ok(id);
    }
    let name = required_string(params, "deck")?;
    let decks = store.deck_list()?;
    find_deck(&decks, name).map(|deck| deck.id).ok_or_else(|| {
        ranki_model::StoreError::NotFound(format!("deck not found: {name}"))
            .into()
    })
}

fn deck_preset(
    store: &Collection,
    deck_id: Id,
) -> Result<Option<DeckPreset>, RpcError> {
    let decks = store.effective_decks()?;
    let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
        return Ok(None);
    };
    Ok(store
        .deck_presets()?
        .into_iter()
        .find(|preset| preset.id == deck.preset_id))
}

pub fn get_deck_config(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_id = deck_config_target(store, params)?;
    let preset = deck_preset(store, deck_id)?.ok_or_else(|| {
        ranki_model::StoreError::NotFound(format!(
            "deck config for deck {deck_id}"
        ))
    })?;
    Ok(ranki_storage::preset_to_json(&preset))
}

/// Writes the daily limits of one deck config; other fields are left alone.
pub fn save_deck_config(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let config = params.get("config").ok_or_else(|| {
        InterfaceError::new(
            ErrorCode::InvalidData,
            String::from("missing parameter: config"),
        )
    })?;
    let id = config.get("id").and_then(Value::as_i64).ok_or_else(|| {
        InterfaceError::new(
            ErrorCode::InvalidData,
            String::from("missing parameter: config.id"),
        )
    })?;
    let mut presets = store.deck_presets()?;
    let mut preset = presets
        .drain(..)
        .find(|preset| preset.id == id)
        .ok_or_else(|| {
            ranki_model::StoreError::NotFound(format!("deck config {id}"))
        })?;
    if let Some(limit) = config_per_day(config, "new")? {
        preset.new_per_day = limit;
    }
    if let Some(limit) = config_per_day(config, "rev")? {
        preset.reviews_per_day = limit;
    }
    store.write_preset(&preset)?;
    Ok(json!(true))
}

fn config_per_day(
    config: &Value,
    group: &str,
) -> Result<Option<u32>, RpcError> {
    let Some(value) = config.pointer(&format!("/{group}/perDay")) else {
        return Ok(None);
    };
    value
        .as_u64()
        .and_then(|limit| u32::try_from(limit).ok())
        .filter(|limit| *limit <= MAX_LIMIT)
        .map_or_else(
            || {
                Err(InterfaceError::new(
                    ErrorCode::InvalidData,
                    format!("invalid parameter: config.{group}.perDay"),
                )
                .into())
            },
            |limit| Ok(Some(limit)),
        )
}
