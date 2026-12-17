use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::DeckPreset;
use serde_json::Value;
use serde_json::json;

use crate::connect::dispatch::ActionContext;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::error::ErrorCode;
use crate::error::InterfaceError;
use crate::store::find_deck_named;
use crate::store::validate_daily_limit;

pub fn deck_names(ctx: &ActionContext<'_>) -> Result<Value, RpcError> {
    let decks = ctx.store.decks()?;
    Ok(json!(
        decks
            .iter()
            .map(|deck| deck.name.as_str())
            .collect::<Vec<_>>()
    ))
}

pub fn deck_names_and_ids(ctx: &ActionContext<'_>) -> Result<Value, RpcError> {
    let decks = ctx.store.deck_list()?;
    Ok(json!(
        decks
            .iter()
            .map(|deck| json!({"name": deck.name, "id": deck.id}))
            .collect::<Vec<_>>()
    ))
}

pub fn create_deck(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let name = param_str(params, "deck")?;
    Ok(json!(ctx.store.create_deck(name)?.id))
}

fn required_string<'a>(
    params: &'a Value,
    key: &str,
) -> Result<&'a str, RpcError> {
    param_str(params, key).map_err(|error| {
        InterfaceError::new(ErrorCode::InvalidData, error.to_string())
    })
}

fn named_deck_id(
    decks: &[ranki_model::Deck],
    name: &str,
) -> Result<Id, RpcError> {
    find_deck_named(decks, name)
        .map(|deck| deck.id)
        .ok_or_else(|| {
            ranki_model::StoreError::NotFound(format!("deck not found: {name}"))
                .into()
        })
}
// Reads the full deck list so the empty Default deck stays reachable by name.
fn deck_id_param(
    ctx: &ActionContext<'_>,
    params: &Value,
) -> Result<Id, RpcError> {
    if let Some(id) = params.get("id").and_then(Value::as_i64) {
        return Ok(id);
    }
    let name = required_string(params, "deck")?;
    named_deck_id(&ctx.store.deck_list()?, name)
}

pub fn rename_deck(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let id = deck_id_param(ctx, params)?;
    let new_name = required_string(params, "newName")?;
    ctx.store.rename_deck(id, new_name)?;
    Ok(Value::Null)
}

pub fn delete_deck(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let id = deck_id_param(ctx, params)?;
    ctx.store.remove_deck(id)?;
    Ok(Value::Null)
}

fn deck_preset(
    ctx: &ActionContext<'_>,
    deck_id: Id,
) -> Result<Option<DeckPreset>, RpcError> {
    let decks = ctx.store.effective_decks()?;
    let Some(deck) = decks.iter().find(|deck| deck.id == deck_id) else {
        return Ok(None);
    };
    Ok(ctx
        .store
        .deck_presets()?
        .into_iter()
        .find(|preset| preset.id == deck.preset_id))
}

pub fn get_deck_config(
    ctx: &ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_id = deck_id_param(ctx, params)?;
    let preset = deck_preset(ctx, deck_id)?.ok_or_else(|| {
        ranki_model::StoreError::NotFound(format!(
            "deck config for deck {deck_id}"
        ))
    })?;
    Ok(ranki_storage::preset_to_json(&preset))
}

const WRITTEN_CONFIG_PATHS: [&str; 6] = [
    "new.perDay",
    "rev.perDay",
    "desiredRetention",
    "fsrsWeights",
    "fsrsParams5",
    "fsrsParams6",
];

const SERVER_STAMPED_PATHS: [&str; 3] = ["id", "mod", "usn"];

fn collect_unsupported(
    incoming: &Value,
    current: Option<&Value>,
    path: &str,
) -> Vec<String> {
    let Some(object) = incoming.as_object() else {
        return unsupported_leaf(incoming, current, path);
    };
    let mut found = Vec::new();
    for (key, value) in object {
        let child = join_field_path(path, key);
        let current_child = current.and_then(|value| value.get(key));
        found.extend(collect_unsupported(value, current_child, &child));
    }
    found
}

fn join_field_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn unsupported_leaf(
    incoming: &Value,
    current: Option<&Value>,
    path: &str,
) -> Vec<String> {
    if WRITTEN_CONFIG_PATHS.contains(&path)
        || SERVER_STAMPED_PATHS.contains(&path)
        || path == "name"
    {
        return Vec::new();
    }
    if current.is_some_and(|value| json_equal(value, incoming)) {
        return Vec::new();
    }
    let label = if path.is_empty() {
        String::from("config")
    } else {
        format!("config.{path}")
    };
    vec![label]
}

fn json_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
                return x == y;
            }
            if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
                return x == y;
            }
            a.as_f64()
                .zip(b.as_f64())
                .is_some_and(|(x, y)| x.total_cmp(&y).is_eq())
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

fn f32_param(number: f64) -> Option<f32> {
    if !number.is_finite() {
        return None;
    }
    number.to_string().parse::<f32>().ok()
}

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
        let Some(number) = item
            .as_f64()
            .filter(|number| number.is_finite())
            .and_then(f32_param)
        else {
            return Err(invalid());
        };
        weights.push(number);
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

fn apply_retention(
    config: &Value,
    preset: &mut DeckPreset,
) -> Result<(), RpcError> {
    let Some(value) = config.get("desiredRetention") else {
        return Ok(());
    };
    let retention = value
        .as_f64()
        .filter(|number| number.is_finite() && (0.7..=0.99).contains(number))
        .and_then(f32_param)
        .ok_or_else(|| {
            RpcError::from(InterfaceError::new(
                ErrorCode::InvalidData,
                String::from("invalid parameter: config.desiredRetention"),
            ))
        })?;
    preset.desired_retention = retention;
    Ok(())
}

pub fn save_deck_config(
    ctx: &mut ActionContext<'_>,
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
    let mut presets = ctx.store.deck_presets()?;
    let Some(position) = presets.iter().position(|preset| preset.id == id)
    else {
        return Err(ranki_model::StoreError::NotFound(format!(
            "deck config {id}"
        ))
        .into());
    };
    let mut preset = presets.remove(position);
    let current = ranki_storage::preset_to_json(&preset);
    let unsupported = collect_unsupported(config, Some(&current), "");
    if !unsupported.is_empty() {
        return Err(InterfaceError::new(
            ErrorCode::InvalidData,
            format!(
                "unsupported deck config fields: {}",
                unsupported.join(", ")
            ),
        ));
    }
    if let Some(limit) = config_per_day(config, "new")? {
        preset.new_per_day = limit;
    }
    if let Some(limit) = config_per_day(config, "rev")? {
        preset.reviews_per_day = limit;
    }
    apply_config_name(config, &presets, &mut preset)?;
    apply_retention(config, &mut preset)?;
    if let Some(weights) = config_weights(config, "fsrsWeights")? {
        preset.fsrs_params_4 = weights;
    }
    if let Some(weights) = config_weights(config, "fsrsParams5")? {
        preset.fsrs_params_5 = weights;
    }
    if let Some(weights) = config_weights(config, "fsrsParams6")? {
        preset.fsrs_params_6 = weights;
    }
    ctx.store.write_preset(&preset)?;
    Ok(json!(true))
}

fn config_per_day(
    config: &Value,
    group: &str,
) -> Result<Option<u32>, RpcError> {
    let Some(value) = config.pointer(&format!("/{group}/perDay")) else {
        return Ok(None);
    };
    let limit = value
        .as_u64()
        .and_then(|limit| u32::try_from(limit).ok())
        .and_then(|limit| validate_daily_limit(limit).ok());
    limit.map_or_else(
        || {
            Err(InterfaceError::new(
                ErrorCode::InvalidData,
                format!("invalid parameter: config.{group}.perDay"),
            ))
        },
        |validated| Ok(Some(validated)),
    )
}

pub fn deck_config_names(ctx: &ActionContext<'_>) -> Result<Value, RpcError> {
    Ok(json!(
        ctx.store
            .deck_presets()?
            .iter()
            .map(|preset| preset.name.clone())
            .collect::<Vec<_>>()
    ))
}

fn fresh_preset_id() -> Id {
    let now_ms = ranki_model::now_ms().unwrap_or_default();
    ranki_model::next_id(now_ms)
}

fn preset_name_param(params: &Value) -> Result<String, RpcError> {
    let name = param_str(params, "name")?.trim();
    if name.is_empty() {
        return Err(InterfaceError::new(
            ErrorCode::InvalidData,
            String::from("invalid parameter: name"),
        ));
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
        ));
    }
    Ok(())
}

fn stamp_new_preset(preset: &mut DeckPreset, name: String) -> Id {
    preset.id = fresh_preset_id();
    preset.name = name;
    preset.id
}

pub fn create_deck_config(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let name = preset_name_param(params)?;
    let presets = ctx.store.deck_presets()?;
    check_preset_name_free(&presets, &name)?;
    let mut preset = presets
        .iter()
        .find(|preset| preset.id == 1)
        .or_else(|| presets.first())
        .cloned()
        .unwrap_or_default();
    let id = stamp_new_preset(&mut preset, name);
    ctx.store.write_preset(&preset)?;
    Ok(json!(id))
}

pub fn clone_deck_config(
    ctx: &mut ActionContext<'_>,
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
    let presets = ctx.store.deck_presets()?;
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
    ctx.store.write_preset(&preset)?;
    Ok(json!(id))
}

pub fn set_deck_config_id(
    ctx: &ActionContext<'_>,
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
    if !ctx
        .store
        .deck_presets()?
        .iter()
        .any(|preset| preset.id == config_id)
    {
        return Err(ranki_model::StoreError::NotFound(format!(
            "deck config {config_id}"
        ))
        .into());
    }
    let mut decks = ctx.store.effective_decks()?;
    let deck = decks
        .iter_mut()
        .find(|deck| deck.id == deck_id)
        .ok_or_else(|| {
            ranki_model::StoreError::NotFound(format!("deck {deck_id}"))
        })?;
    deck.preset_id = config_id;
    ctx.store.write_deck(deck)?;
    Ok(Value::Null)
}
