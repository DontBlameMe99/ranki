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

#[cfg(test)]
mod tests {
    use ranki_model::MathSyntax;
    use ranki_model::Store;
    use serde_json::Value;
    use serde_json::json;

    use crate::connect::dispatch::handle_body;
    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::media;
    use crate::connect::test_support::scheduler;

    #[test]
    fn deck_names_are_returned() {
        let (_dir, mut store) = fixture();
        assert_eq!(
            call(&mut store, "deckNames", json!({})),
            json!(["Default"])
        );
    }

    #[test]
    fn create_deck_returns_an_id() {
        let (_dir, mut store) = fixture();
        let id = call(&mut store, "createDeck", json!({"deck": "A::B"}))
            .as_i64()
            .unwrap();
        assert!(id > 0);
        assert!(
            call(&mut store, "deckNames", json!({}))
                .as_array()
                .unwrap()
                .contains(&json!("A::B"))
        );
    }

    #[test]
    fn rename_deck_and_delete_deck_update_the_deck_list() {
        let (_dir, mut store) = fixture();
        let id = call(&mut store, "createDeck", json!({"deck": "Old::Child"}))
            .as_i64()
            .unwrap();
        assert_eq!(
            call(
                &mut store,
                "renameDeck",
                json!({"deck": "Old::Child", "newName": "New::Child"})
            ),
            json!(null)
        );
        let names = call(&mut store, "deckNames", json!({}));
        assert!(names.as_array().unwrap().contains(&json!("New::Child")));
        assert!(!names.as_array().unwrap().contains(&json!("Old::Child")));

        assert_eq!(
            call(&mut store, "deleteDeck", json!({"deck": "new::child"})),
            json!(null)
        );
        let names = call(&mut store, "deckNames", json!({}));
        assert!(!names.as_array().unwrap().contains(&json!("New::Child")));
        assert!(store.decks().unwrap().iter().all(|deck| deck.id != id));
    }

    #[test]
    fn deck_config_reaches_the_default_deck_by_name() {
        let (_dir, mut store) = fixture();
        let config =
            call(&mut store, "getDeckConfig", json!({"deck": "default"}));
        assert_eq!(config["id"], json!(1));
        assert_eq!(config["name"], json!("Default"));
        assert_eq!(config["new"]["perDay"], json!(20));
    }

    #[test]
    fn deck_config_reports_a_preset_and_saves_its_limits() {
        let (_dir, mut store) = fixture();
        let deck_id = call(&mut store, "createDeck", json!({"deck": "Limits"}))
            .as_i64()
            .unwrap();
        let config = call(&mut store, "getDeckConfig", json!({"id": deck_id}));
        assert_eq!(config["name"], json!("Default"));
        assert_eq!(config["new"]["perDay"], json!(20));
        assert_eq!(config["rev"]["perDay"], json!(200));
        let config_id = config["id"].as_i64().unwrap();

        assert_eq!(
            call(
                &mut store,
                "saveDeckConfig",
                json!({
                    "config": {
                        "id": config_id,
                        "new": {"perDay": 5},
                        "rev": {"perDay": 40},
                    }
                })
            ),
            json!(true)
        );

        let config =
            call(&mut store, "getDeckConfig", json!({"deck": "limits"}));
        assert_eq!(config["new"]["perDay"], json!(5));
        assert_eq!(config["rev"]["perDay"], json!(40));
        let settings = store.deck_settings(deck_id).unwrap().unwrap();
        assert_eq!(settings.new_per_day, 5);
        assert_eq!(settings.reviews_per_day, 40);

        // A deck's own limit outranks its config, as in Anki: writing it gives
        // the deck a private config, so updating the shared one leaves it alone.
        let mut own = store.deck_settings(deck_id).unwrap().unwrap();
        own.new_per_day = 2;
        store.write_deck_settings(deck_id, &own).unwrap();
        call(
            &mut store,
            "saveDeckConfig",
            json!({"config": {"id": config_id, "new": {"perDay": 9}}}),
        );
        assert_eq!(
            call(&mut store, "getDeckConfig", json!({"deck": "Default"}))["new"]
                ["perDay"],
            json!(9)
        );
        assert_eq!(
            store.deck_settings(deck_id).unwrap().unwrap().new_per_day,
            2
        );
    }

    #[test]
    fn deck_actions_report_stable_error_codes() {
        let (_dir, mut store) = fixture();
        let cases = [
            (
                br#"{"action":"deleteDeck","version":6,"params":{"deck":"Missing"}}"#.as_slice(),
                Some("not_found"),
            ),
            (
                br#"{"action":"deleteDeck","version":6,"params":{"deck":"Default"}}"#.as_slice(),
                Some("invalid_data"),
            ),
            (
                br#"{"action":"renameDeck","version":6,"params":{"id":999}}"#.as_slice(),
                Some("invalid_data"),
            ),
            (
                br#"{"action":"renameDeck","version":6,"params":{"id":999,"newName":"New"}}"#.as_slice(),
                Some("not_found"),
            ),
        ];
        for (body, expected) in cases {
            let response = handle_body(
                &mut store,
                media(),
                body,
                &scheduler(),
                MathSyntax::Latex,
            );
            assert_eq!(response.result, Value::Null);
            assert_eq!(response.error_code, expected, "{body:?}");
        }
    }
}
