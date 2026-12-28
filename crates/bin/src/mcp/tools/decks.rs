use ranki_core::Store;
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
use crate::store::find_deck_by_id;
use crate::store::get_deck_limits;
use crate::store::update_deck_limits;

impl RankiMcp {
    pub(super) fn list_decks_data(&self) -> Result<Json<DeckList>, ToolError> {
        let decks = self.store()?.decks()?;
        Ok(Json(DeckList {
            decks: decks.iter().map(deck_view).collect(),
        }))
    }

    pub(super) fn create_deck_data(
        &self,
        input: &CreateDeckInput,
    ) -> Result<Json<DeckView>, ToolError> {
        require_confirm(input.confirm)?;
        let name = validate_deck_name(&input.name)?;
        let deck = self.store()?.create_deck(name)?;
        Ok(Json(deck_view(&deck)))
    }

    pub(super) fn rename_deck_data(
        &self,
        input: &RenameDeckInput,
    ) -> Result<Json<DeckView>, ToolError> {
        require_confirm(input.confirm)?;
        let name = validate_deck_name(&input.name)?;
        let deck = self.store()?.rename_deck(input.id, name)?;
        Ok(Json(deck_view(&deck)))
    }

    pub(super) fn remove_deck_data(
        &self,
        input: &RemoveDeckInput,
    ) -> Result<Json<DeckView>, ToolError> {
        require_confirm(input.confirm)?;
        let mut store = self.store()?;
        let deck = find_deck_by_id(&store.deck_list()?, input.id)
            .cloned()
            .ok_or_else(|| {
                ToolError::from(ranki_model::StoreError::NotFound(format!(
                    "deck {}",
                    input.id
                )))
            })?;
        store.remove_deck(input.id)?;
        Ok(Json(deck_view(&deck)))
    }
}

fn deck_name(
    store: &ranki_storage::Collection,
    deck_id: ranki_model::Id,
) -> Result<String, ToolError> {
    find_deck_by_id(&store.deck_list()?, deck_id)
        .map(|deck| deck.name.clone())
        .ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "deck {deck_id}"
            )))
        })
}

impl RankiMcp {
    pub(super) fn get_deck_config_data(
        &self,
        input: &GetDeckConfigInput,
    ) -> Result<Json<DeckConfigView>, ToolError> {
        let store = self.store()?;
        let deck_id =
            resolve_deck_id(&store, input.deck_id, input.deck_name.as_deref())?
                .ok_or_else(|| invalid("deck_id or deck_name is required"))?;
        let settings = get_deck_limits(&store, deck_id)?;
        let name = deck_name(&store, deck_id)?;
        Ok(Json(DeckConfigView::from_settings(
            deck_id, name, &settings,
        )))
    }

    pub(super) fn set_deck_config_data(
        &self,
        input: &SetDeckConfigInput,
    ) -> Result<Json<DeckConfigView>, ToolError> {
        require_confirm(input.confirm)?;
        if input.new_per_day.is_none() && input.reviews_per_day.is_none() {
            return Err(
                invalid("new_per_day or reviews_per_day is required").into()
            );
        }
        let mut store = self.store()?;
        let deck_id =
            resolve_deck_id(&store, input.deck_id, input.deck_name.as_deref())?
                .ok_or_else(|| invalid("deck_id or deck_name is required"))?;
        let new_limit =
            input.new_per_day.map(validate_daily_limit).transpose()?;
        let reviews_limit = input
            .reviews_per_day
            .map(validate_daily_limit)
            .transpose()?;
        let mut settings = get_deck_limits(&store, deck_id)?;
        if update_deck_limits(&mut settings, new_limit, reviews_limit) {
            store.write_deck_settings(deck_id, &settings)?;
        }
        let name = deck_name(&store, deck_id)?;
        Ok(Json(DeckConfigView::from_settings(
            deck_id, name, &settings,
        )))
    }
}
