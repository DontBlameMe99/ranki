mod errors;
mod package;
mod serve;
mod tools;

use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use rmcp::Json;
use rmcp::handler::server::wrapper::Parameters;
use tempfile::TempDir;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::AddNoteInput;
use crate::mcp::inputs::FindCardsInput;

fn ok<T>(result: Result<Json<T>, ToolError>) -> T {
    result
        .map(|value| value.0)
        .ok()
        .unwrap_or_else(|| panic!("tool failed"))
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

fn add_card(server: &RankiMcp, front: &str) -> Id {
    ok(server.add_note(Parameters(add_input(front)))).card_ids[0]
}

fn mcp_server_with_syntax(syntax: MathSyntax) -> (TempDir, RankiMcp) {
    let directory = tempfile::tempdir().unwrap();
    let paths = ranki_model::DataPaths::new(directory.path());
    let collection = Collection::create(&paths.collection).unwrap();
    let settings = ranki_model::Settings {
        paths,
        math_syntax: syntax,
        ..ranki_model::Settings::default()
    };
    let scheduler = ranki_core::from_settings(&settings);
    let server = RankiMcp::new(collection, &settings, scheduler);
    (directory, server)
}

fn mcp_server() -> (TempDir, RankiMcp) {
    mcp_server_with_syntax(MathSyntax::Latex)
}
