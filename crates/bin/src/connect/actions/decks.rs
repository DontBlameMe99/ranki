//! Deck actions: listing, creating, renaming, and deleting decks.

use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::Collection;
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
