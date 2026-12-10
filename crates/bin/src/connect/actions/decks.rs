//! Deck actions: listing, creating, renaming, and deleting decks.

use ranki_model::Id;
use ranki_model::Store;
use ranki_model::config::MAX_LIMIT;
use ranki_storage::Collection;
use ranki_storage::DeckPreset;
use serde_json::Value;
use serde_json::json;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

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

pub fn deck_names_and_ids(store: &Collection) -> Result<Value, RpcError> {
    let decks = store.deck_list()?;
    Ok(json!(
        decks
            .iter()
            .map(|deck| json!({"name": deck.name, "id": deck.id}))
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

/// Config paths this server writes through. A client that sends any other
/// value back unchanged is echoing what `getDeckConfig` returned, so that
/// passes. A changed value we cannot write is rejected by name instead of
/// being dropped silently.
const WRITTEN_CONFIG_PATHS: [&str; 6] = [
    "new.perDay",
    "rev.perDay",
    "desiredRetention",
    "fsrsWeights",
    "fsrsParams5",
    "fsrsParams6",
];

/// Stamped by the server on every write, so a client's copy is never a change.
const SERVER_STAMPED_PATHS: [&str; 3] = ["id", "mod", "usn"];

#[expect(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    reason = "the walk nests by config shape, not by choice"
)]
fn collect_unsupported(
    incoming: &Value,
    current: Option<&Value>,
    path: &str,
    out: &mut Vec<String>,
) {
    if let Some(object) = incoming.as_object() {
        for (key, value) in object {
            let child = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            let current_child = current.and_then(|value| value.get(key));
            collect_unsupported(value, current_child, &child, out);
        }
        return;
    }
    if WRITTEN_CONFIG_PATHS.contains(&path)
        || SERVER_STAMPED_PATHS.contains(&path)
        || path == "name"
    {
        return;
    }
    if current.is_none_or(|value| !json_equal(value, incoming)) {
        out.push(if path.is_empty() {
            String::from("config")
        } else {
            format!("config.{path}")
        });
    }
}

/// JSON equality that treats `1` and `1.0` as the same number, because a
/// JavaScript or Go client round trip loses the fraction on whole floats.
#[expect(
    clippy::float_cmp,
    reason = "whole floats must compare equal after a client round trip"
)]
fn json_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => {
            a.as_i64().zip(b.as_i64()).is_some_and(|(x, y)| x == y)
                || a.as_u64().zip(b.as_u64()).is_some_and(|(x, y)| x == y)
                || a.as_f64().zip(b.as_f64()).is_some_and(|(x, y)| x == y)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter().zip(b.iter()).all(|(x, y)| json_equal(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.get(key).is_some_and(|other| json_equal(value, other))
                })
        }
        _ => left == right,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "FSRS weights are stored as f32"
)]
fn config_weights(
    config: &Value,
    key: &str,
) -> Result<Option<Vec<f32>>, RpcError> {
    let Some(value) = config.get(key) else {
        return Ok(None);
    };
    let invalid = || {
        RpcError::from(InterfaceError::new(
            ErrorCode::InvalidData,
            format!("invalid parameter: config.{key}"),
        ))
    };
    let Some(items) = value.as_array() else {
        return Err(invalid());
    };
    let mut weights = Vec::with_capacity(items.len());
    for item in items {
        let Some(number) = item.as_f64().filter(|number| number.is_finite())
        else {
            return Err(invalid());
        };
        weights.push(number as f32);
    }
    Ok(Some(weights))
}

fn apply_config_name(
    config: &Value,
    presets: &[DeckPreset],
    preset: &mut DeckPreset,
) -> Result<(), RpcError> {
    let Some(value) = config.get("name") else {
        return Ok(());
    };
    let text = value
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| {
            RpcError::from(InterfaceError::new(
                ErrorCode::InvalidData,
                String::from("invalid parameter: config.name"),
            ))
        })?
        .trim();
    if !text.eq_ignore_ascii_case(&preset.name) {
        check_preset_name_free(presets, text)?;
    }
    text.clone_into(&mut preset.name);
    Ok(())
}
/// Writes the deck config fields a client sends through the preset store:
/// the daily limits, the name, desired retention, and the FSRS weights.
/// Any other changed field is rejected by name before anything is written.
#[expect(
    clippy::cast_possible_truncation,
    reason = "desired retention is stored as f32"
)]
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
    let Some(position) = presets.iter().position(|preset| preset.id == id)
    else {
        return Err(ranki_model::StoreError::NotFound(format!(
            "deck config {id}"
        ))
        .into());
    };
    let mut preset = presets.remove(position);
    let current = ranki_storage::preset_to_json(&preset);
    let mut unsupported = Vec::new();
    collect_unsupported(config, Some(&current), "", &mut unsupported);
    if !unsupported.is_empty() {
        return Err(InterfaceError::new(
            ErrorCode::InvalidData,
            format!(
                "unsupported deck config fields: {}",
                unsupported.join(", ")
            ),
        )
        .into());
    }
    if let Some(limit) = config_per_day(config, "new")? {
        preset.new_per_day = limit;
    }
    if let Some(limit) = config_per_day(config, "rev")? {
        preset.reviews_per_day = limit;
    }
    apply_config_name(config, &presets, &mut preset)?;
    if let Some(value) = config.get("desiredRetention") {
        let retention = value
            .as_f64()
            .filter(|number| {
                number.is_finite() && (0.7..=0.99).contains(number)
            })
            .ok_or_else(|| {
                RpcError::from(InterfaceError::new(
                    ErrorCode::InvalidData,
                    String::from("invalid parameter: config.desiredRetention"),
                ))
            })?;
        preset.desired_retention = retention as f32;
    }
    if let Some(weights) = config_weights(config, "fsrsWeights")? {
        preset.fsrs_params_4 = weights;
    }
    if let Some(weights) = config_weights(config, "fsrsParams5")? {
        preset.fsrs_params_5 = weights;
    }
    if let Some(weights) = config_weights(config, "fsrsParams6")? {
        preset.fsrs_params_6 = weights;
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

pub fn deck_config_names(store: &Collection) -> Result<Value, RpcError> {
    Ok(json!(
        store
            .deck_presets()?
            .iter()
            .map(|preset| preset.name.clone())
            .collect::<Vec<_>>()
    ))
}

fn fresh_preset_id() -> Id {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or_default())
        .unwrap_or_default();
    ranki_model::next_id(now_ms)
}

fn preset_name_param(params: &Value) -> Result<String, RpcError> {
    let name = param_str(params, "name")?.trim();
    if name.is_empty() {
        return Err(InterfaceError::new(
            ErrorCode::InvalidData,
            String::from("invalid parameter: name"),
        )
        .into());
    }
    Ok(name.to_owned())
}

fn check_preset_name_free(
    presets: &[DeckPreset],
    name: &str,
) -> Result<(), RpcError> {
    if presets
        .iter()
        .any(|preset| preset.name.eq_ignore_ascii_case(name))
    {
        return Err(InterfaceError::new(
            ErrorCode::InvalidData,
            format!("deck config already exists: {name}"),
        )
        .into());
    }
    Ok(())
}

fn stamp_new_preset(preset: &mut DeckPreset, name: String) -> Id {
    preset.id = fresh_preset_id();
    preset.name = name;
    preset.id
}

pub fn create_deck_config(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let name = preset_name_param(params)?;
    let presets = store.deck_presets()?;
    check_preset_name_free(&presets, &name)?;
    let mut preset = presets
        .iter()
        .find(|preset| preset.id == 1)
        .or_else(|| presets.first())
        .cloned()
        .unwrap_or_default();
    let id = stamp_new_preset(&mut preset, name);
    store.write_preset(&preset)?;
    Ok(json!(id))
}

pub fn clone_deck_config(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let source_id = params
        .get("deckConfigId")
        .and_then(Value::as_i64)
        .ok_or_else(|| {
            RpcError::from(InterfaceError::new(
                ErrorCode::InvalidData,
                String::from("invalid parameter: deckConfigId"),
            ))
        })?;
    let name = preset_name_param(params)?;
    let presets = store.deck_presets()?;
    check_preset_name_free(&presets, &name)?;
    let mut preset = presets
        .into_iter()
        .find(|preset| preset.id == source_id)
        .ok_or_else(|| {
            ranki_model::StoreError::NotFound(format!(
                "deck config {source_id}"
            ))
        })?;
    let id = stamp_new_preset(&mut preset, name);
    store.write_preset(&preset)?;
    Ok(json!(id))
}

pub fn set_deck_config_id(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_id =
        params
            .get("deckId")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                RpcError::from(InterfaceError::new(
                    ErrorCode::InvalidData,
                    String::from("invalid parameter: deckId"),
                ))
            })?;
    let config_id = params
        .get("deckConfigId")
        .and_then(Value::as_i64)
        .ok_or_else(|| {
            RpcError::from(InterfaceError::new(
                ErrorCode::InvalidData,
                String::from("invalid parameter: deckConfigId"),
            ))
        })?;
    if !store
        .deck_presets()?
        .iter()
        .any(|preset| preset.id == config_id)
    {
        return Err(ranki_model::StoreError::NotFound(format!(
            "deck config {config_id}"
        ))
        .into());
    }
    let mut decks = store.effective_decks()?;
    let deck = decks
        .iter_mut()
        .find(|deck| deck.id == deck_id)
        .ok_or_else(|| {
            ranki_model::StoreError::NotFound(format!("deck {deck_id}"))
        })?;
    deck.preset_id = config_id;
    store.write_deck(deck)?;
    Ok(Value::Null)
}
