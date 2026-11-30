//! Shared fixtures for the connect server tests.

use std::path::Path;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

use crate::connect::dispatch::handle_body;
use crate::connect::rpc::RpcResponse;

pub fn fixture() -> (TempDir, Collection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collection.anki2");
    (dir, Collection::create(&path).unwrap())
}

pub fn scheduler() -> FsrsScheduler {
    ranki_core::from_settings(&ranki_model::Settings::default())
}

pub fn media() -> &'static Path {
    Path::new("unused-media")
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the helper builds a JSON-RPC envelope from an owned payload"
)]
pub fn call(store: &mut Collection, action: &str, params: Value) -> Value {
    let body = serde_json::to_vec(&json!({
        "action": action, "version": 6, "params": params,
    }))
    .unwrap();
    let response =
        handle_body(store, media(), &body, &scheduler(), MathSyntax::Latex);
    assert_eq!(response.error, None);
    response.result
}

pub fn note(deck: &str) -> Value {
    json!({
        "deckName": deck,
        "modelName": "Basic",
        "fields": {"Front": "Question", "Back": "Answer"},
        "tags": ["test"],
    })
}

pub fn add_card(store: &mut Collection) -> i64 {
    call(store, "addNote", json!({"note": note("Default")}))
        .as_i64()
        .unwrap()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the helper builds an owned JSON-RPC envelope"
)]
pub fn call_media(
    dir: &TempDir,
    store: &mut Collection,
    payload: Value,
) -> RpcResponse {
    let body = serde_json::to_vec(&json!({
        "action": "addNote", "version": 6, "params": payload,
    }))
    .unwrap();
    handle_body(
        store,
        &dir.path().join("collection.media"),
        &body,
        &scheduler(),
        MathSyntax::Latex,
    )
}
