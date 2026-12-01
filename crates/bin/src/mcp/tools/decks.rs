//! Deck tools: listing, creation, renaming, and removal.

use ranki_model::Store;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::error::invalid;
use crate::mcp::inputs::CreateDeckInput;
use crate::mcp::inputs::GetDeckConfigInput;
use crate::mcp::inputs::RemoveDeckInput;
use crate::mcp::inputs::RenameDeckInput;
use crate::mcp::inputs::SetDeckConfigInput;
use crate::mcp::inputs::require_confirm;
use crate::mcp::inputs::resolve_deck_id;
use crate::mcp::inputs::validate_daily_limit;
use crate::mcp::inputs::validate_deck_name;
use crate::mcp::views::DeckConfigView;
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

fn deck_name(
    store: &ranki_storage::Collection,
    deck_id: ranki_model::Id,
) -> Result<String, ToolError> {
    store
        .deck_list()?
        .into_iter()
        .find(|deck| deck.id == deck_id)
        .map(|deck| deck.name)
        .ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "deck {deck_id}"
            )))
        })
}

pub(super) fn get_deck_config(
    server: &RankiMcp,
    input: &GetDeckConfigInput,
) -> Result<Json<DeckConfigView>, ToolError> {
    let store = server.store()?;
    let deck_id =
        resolve_deck_id(&store, input.deck_id, input.deck_name.as_deref())?
            .ok_or_else(|| invalid("deck_id or deck_name is required"))?;
    let settings = store.deck_settings(deck_id)?.unwrap_or_default();
    let name = deck_name(&store, deck_id)?;
    Ok(Json(DeckConfigView {
        id: deck_id,
        name,
        new_per_day: settings.new_per_day,
        reviews_per_day: settings.reviews_per_day,
    }))
}

pub(super) fn set_deck_config(
    server: &RankiMcp,
    input: &SetDeckConfigInput,
) -> Result<Json<DeckConfigView>, ToolError> {
    require_confirm(input.confirm)?;
    if input.new_per_day.is_none() && input.reviews_per_day.is_none() {
        return Err(
            invalid("new_per_day or reviews_per_day is required").into()
        );
    }
    let mut store = server.store()?;
    let deck_id =
        resolve_deck_id(&store, input.deck_id, input.deck_name.as_deref())?
            .ok_or_else(|| invalid("deck_id or deck_name is required"))?;
    let mut settings = store.deck_settings(deck_id)?.unwrap_or_default();
    if let Some(limit) = input.new_per_day {
        settings.new_per_day = validate_daily_limit(limit)?;
    }
    if let Some(limit) = input.reviews_per_day {
        settings.reviews_per_day = validate_daily_limit(limit)?;
    }
    store.write_deck_settings(deck_id, &settings)?;
    let name = deck_name(&store, deck_id)?;
    Ok(Json(DeckConfigView {
        id: deck_id,
        name,
        new_per_day: settings.new_per_day,
        reviews_per_day: settings.reviews_per_day,
    }))
}
