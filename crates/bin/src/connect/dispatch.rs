//! Routes a parsed request to the action handler that answers it.

use std::path::Path;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::connect::actions::card_state::change_deck;
use crate::connect::actions::card_state::set_suspended;
use crate::connect::actions::cards::answer_cards;
use crate::connect::actions::cards::cards_info;
use crate::connect::actions::cards::find_cards;
use crate::connect::actions::decks::create_deck;
use crate::connect::actions::decks::deck_names;
use crate::connect::actions::decks::delete_deck;
use crate::connect::actions::decks::get_deck_config;
use crate::connect::actions::decks::rename_deck;
use crate::connect::actions::decks::save_deck_config;
use crate::connect::actions::models::model_field_names;
use crate::connect::actions::models::model_names;
use crate::connect::actions::notes::add_note;
use crate::connect::actions::notes::update_note_fields;
use crate::connect::rpc::API_VERSION;
use crate::connect::rpc::RpcError;
use crate::connect::rpc::RpcRequest;
use crate::connect::rpc::RpcResponse;
#[cfg(test)]
use crate::connect::rpc::parse_request;
use crate::error::ErrorCode;
use crate::error::InterfaceError;

const EMPTY_PARAMS: Value = Value::Null;

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "request dispatch shares the server's explicit inputs"
)]
pub fn handle_body(
    store: &mut Collection,
    media_dir: &Path,
    body: &[u8],
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> RpcResponse {
    let request = match parse_request(body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    dispatch_request(store, media_dir, &request, scheduler, math_syntax)
}

pub fn dispatch_without_store(action: &str) -> Option<Result<Value, RpcError>> {
    match action {
        "version" => Some(Ok(json!(API_VERSION))),
        _ => None,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "request dispatch shares the server's explicit inputs"
)]
pub fn dispatch_request(
    store: &mut Collection,
    media_dir: &Path,
    request: &RpcRequest,
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> RpcResponse {
    let params = request.params.as_ref().unwrap_or(&EMPTY_PARAMS);
    match dispatch(
        store,
        media_dir,
        &request.action,
        params,
        scheduler,
        math_syntax,
    ) {
        Ok(result) => RpcResponse::ok(result),
        Err(error) => RpcResponse::error(error),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatch shares one entry point for every action"
)]
pub fn dispatch(
    store: &mut Collection,
    media_dir: &Path,
    action: &str,
    params: &Value,
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> Result<Value, RpcError> {
    if let Some(result) = dispatch_without_store(action) {
        return result;
    }
    match action {
        "deckNames" => deck_names(store),
        "modelNames" => model_names(store),
        "modelFieldNames" => model_field_names(store, params),
        "addNote" => add_note(store, media_dir, params, math_syntax),
        "updateNoteFields" => update_note_fields(store, math_syntax, params),
        "findCards" => find_cards(store, params),
        "cardsInfo" => cards_info(store, params),
        "answerCards" => answer_cards(store, params, scheduler),
        "createDeck" => create_deck(store, params),
        "renameDeck" => rename_deck(store, params),
        "deleteDeck" => delete_deck(store, params),
        "getDeckConfig" => get_deck_config(store, params),
        "saveDeckConfig" => save_deck_config(store, params),
        "suspend" => {
            let suspend = params
                .get("suspend")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            set_suspended(store, params, suspend)
        }
        "unsuspend" => {
            set_suspended(store, params, false)?;
            Ok(Value::Null)
        }
        "changeDeck" => change_deck(store, params),
        _ => Err(InterfaceError::new(
            ErrorCode::Unsupported,
            format!("unsupported action: {action}"),
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::MathSyntax;
    use serde_json::Value;
    use serde_json::json;

    use crate::connect::dispatch::handle_body;
    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::media;
    use crate::connect::test_support::scheduler;

    #[test]
    fn version_returns_six() {
        let (_dir, mut store) = fixture();
        assert_eq!(call(&mut store, "version", json!({})), json!(6));
    }

    #[test]
    fn version_response_bytes_are_the_same_without_params() {
        let (_dir, mut store) = fixture();
        let bodies = [
            br#"{"action":"version","version":6}"#.as_slice(),
            br#"{"action":"version","version":6,"params":{}}"#.as_slice(),
            br#"{"action":"version","version":6,"params":null}"#.as_slice(),
        ];
        let bytes: Vec<String> = bodies
            .iter()
            .map(|body| {
                let response = handle_body(
                    &mut store,
                    media(),
                    body,
                    &scheduler(),
                    MathSyntax::Latex,
                );
                serde_json::to_string(&response).unwrap()
            })
            .collect();
        assert!(bytes.iter().all(|text| text == &bytes[0]));
        assert_eq!(bytes[0], r#"{"result":6,"error":null}"#);
    }

    #[test]
    fn unknown_actions_and_bad_json_report_errors() {
        let (_dir, mut store) = fixture();
        let response = handle_body(
            &mut store,
            media(),
            br#"{"action":"nope","version":6,"params":{}}"#,
            &scheduler(),
            MathSyntax::Latex,
        );
        assert_eq!(response.result, Value::Null);
        assert_eq!(response.error.as_deref(), Some("unsupported action: nope"));
        let response = handle_body(
            &mut store,
            media(),
            b"not json",
            &scheduler(),
            MathSyntax::Latex,
        );
        assert!(response.error.unwrap_or_default().contains("invalid JSON"));
    }

    #[test]
    fn malformed_parameters_report_precise_errors() {
        let (_dir, mut store) = fixture();
        let request = json!({
            "action": "version", "version": 7, "params": {},
        });
        let body = serde_json::to_vec(&request).unwrap();
        let response = handle_body(
            &mut store,
            media(),
            &body,
            &scheduler(),
            MathSyntax::Latex,
        );
        assert_eq!(
            response.error.as_deref(),
            Some("unsupported protocol version: 7")
        );

        let cases = [
            (
                json!({"action":"findCards","params":{"query":42}}),
                "invalid parameter: query",
            ),
            (
                json!({"action":"cardsInfo","params":{"cards":"1"}}),
                "invalid parameter: cards",
            ),
            (
                json!({"action":"cardsInfo","params":{"cards":[1,"x"]}}),
                "invalid card id: \"x\"",
            ),
            (
                json!({"action":"modelFieldNames","params":{"modelName":"Missing"}}),
                "model not found: Missing",
            ),
            (
                json!({"action":"addNote","params":{}}),
                "missing parameter: note",
            ),
            (
                json!({"action":"addNote","params":{"note":{"deckName":"Default","modelName":"Basic","fields":{}}}}),
                "empty question",
            ),
            (
                json!({"action":"addNote","params":{"note":{"deckName":"Missing","modelName":"Basic","fields":{"Front":"Q"}}}}),
                "deck not found: Missing",
            ),
            (
                json!({"action":"answerCards","params":{}}),
                "missing parameter: answers",
            ),
            (
                json!({"action":"answerCards","params":{"answers":{}}}),
                "invalid parameter: answers",
            ),
            (
                json!({"action":"suspend","params":{"cards":[1,"x"]}}),
                "invalid card id: \"x\"",
            ),
        ];
        for (request, expected) in cases {
            let body = serde_json::to_vec(&request).unwrap();
            let response = handle_body(
                &mut store,
                media(),
                &body,
                &scheduler(),
                MathSyntax::Latex,
            );
            assert_eq!(response.error.as_deref(), Some(expected), "{request}");
        }
    }
}
