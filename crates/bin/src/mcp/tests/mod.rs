//! Shared fixtures and the registry-level checks for the MCP server.

mod errors;
mod package;
mod schemas;
mod serve;
mod tools;
mod views;

use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use rmcp::Json;
use rmcp::ServerHandler;
use rmcp::handler::server::wrapper::Parameters;
use tempfile::TempDir;

use crate::error::ErrorCode;
use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::AddNoteInput;
use crate::mcp::inputs::AnswerCardInput;
use crate::mcp::inputs::DueCardsInput;
use crate::mcp::inputs::FindCardsInput;
use crate::mcp::inputs::RatingInput;

fn ok<T>(result: Result<Json<T>, ToolError>) -> T {
    result
        .map(|value| value.0)
        .ok()
        .unwrap_or_else(|| panic!("tool failed"))
}

fn assert_not_found(error: ToolError) {
    let ToolError::Call(mapped) = error else {
        panic!("missing records must be tool errors");
    };
    assert_eq!(mapped.code(), ErrorCode::NotFound);
}

fn assert_schema_descriptions(value: &serde_json::Value) {
    for (name, property) in
        value["properties"].as_object().into_iter().flatten()
    {
        assert!(
            property.get("description").is_some(),
            "{name} needs a schema description"
        );
    }
}

fn add_input(front: &str) -> AddNoteInput {
    AddNoteInput {
        model_id: Some(1),
        model_name: None,
        deck_id: Some(1),
        deck_name: None,
        fields: vec![front.to_owned(), String::from("Back")],
        tags: Vec::new(),
        allow_duplicate: None,
        duplicate_scope: None,
        check_children: None,
        check_all_models: None,
        confirm: true,
    }
}

fn find_input(query: &str) -> FindCardsInput {
    FindCardsInput {
        query: query.to_owned(),
        limit: 20,
        offset: 0,
    }
}

fn due_input() -> DueCardsInput {
    DueCardsInput {
        deck_id: None,
        limit: 20,
        offset: 0,
        now_secs: Some(1_000_000),
        include_notes: true,
    }
}

fn answer_input(card_id: Id) -> AnswerCardInput {
    AnswerCardInput {
        card_id,
        rating: RatingInput::Good,
        elapsed_ms: 1234,
        now_secs: None,
        confirm: true,
    }
}

fn add_card(server: &RankiMcp, front: &str) -> Id {
    ok(server.add_note(Parameters(add_input(front)))).card_ids[0]
}

fn mcp_server_with_syntax(syntax: MathSyntax) -> (TempDir, RankiMcp) {
    let directory = tempfile::tempdir().unwrap();
    let paths = ranki_model::DataPaths::new(directory.path());
    let collection = Collection::create(&paths.collection).unwrap();
    let scheduler =
        ranki_core::from_settings(&ranki_model::Settings::default());
    let server = RankiMcp::new(collection, paths, scheduler, syntax);
    (directory, server)
}

fn mcp_server() -> (TempDir, RankiMcp) {
    mcp_server_with_syntax(MathSyntax::Latex)
}

#[test]
fn tool_metadata_is_discoverable() {
    let (_directory, server) = mcp_server();
    let info = <RankiMcp as ServerHandler>::get_info(&server);
    assert_eq!(info.server_info.name, "Ranki");
    assert!(
        info.instructions
            .as_deref()
            .is_some_and(|text| text.contains("confirm: true"))
    );

    let tools = RankiMcp::tool_router().list_all();
    assert_eq!(tools.len(), 16);
    for tool in tools {
        assert!(tool.title.is_some(), "{} needs a title", tool.name);
        assert!(
            tool.output_schema.is_some(),
            "{} needs an outputSchema",
            tool.name
        );
        let annotations = tool.annotations.as_ref().unwrap();
        assert!(annotations.title.is_some(), "{} needs a title", tool.name);
        assert_eq!(annotations.open_world_hint, Some(false));
    }
}
