//! Deck tools: listing, creation, renaming, and removal.

use ranki_model::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::CreateDeckInput;
use crate::mcp::inputs::RemoveDeckInput;
use crate::mcp::inputs::RenameDeckInput;
use crate::mcp::inputs::require_confirm;
use crate::mcp::inputs::validate_deck_name;
use crate::mcp::views::DeckList;
use crate::mcp::views::DeckView;
use crate::mcp::views::deck_view;

pub(super) fn list_decks(
    server: &RankiMcp,
) -> Result<Json<DeckList>, ToolError> {
    let decks = server.store()?.decks()?;
    Ok(Json(DeckList {
        decks: decks.iter().map(deck_view).collect(),
    }))
}

pub(super) fn create_deck(
    server: &RankiMcp,
    input: &CreateDeckInput,
) -> Result<Json<DeckView>, ToolError> {
    require_confirm(input.confirm)?;
    let name = validate_deck_name(&input.name)?;
    let deck = server.store()?.create_deck(name)?;
    Ok(Json(deck_view(&deck)))
}

pub(super) fn rename_deck(
    server: &RankiMcp,
    input: &RenameDeckInput,
) -> Result<Json<DeckView>, ToolError> {
    require_confirm(input.confirm)?;
    let name = validate_deck_name(&input.name)?;
    let deck = server.store()?.rename_deck(input.id, name)?;
    Ok(Json(deck_view(&deck)))
}

pub(super) fn remove_deck(
    server: &RankiMcp,
    input: &RemoveDeckInput,
) -> Result<Json<DeckView>, ToolError> {
    require_confirm(input.confirm)?;
    let mut store = server.store()?;
    let deck = store
        .deck_list()?
        .into_iter()
        .find(|deck| deck.id == input.id)
        .ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "deck {}",
                input.id
            )))
        })?;
    store.remove_deck(input.id)?;
    Ok(Json(deck_view(&deck)))
}
