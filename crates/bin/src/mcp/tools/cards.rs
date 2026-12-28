use ranki_core::Store;
use ranki_model::DueCardsQuery;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::DueCardsInput;
use crate::mcp::inputs::GetCardInput;
use crate::mcp::inputs::GetCardsInput;
use crate::mcp::inputs::now_or_default;
use crate::mcp::inputs::page_items;
use crate::mcp::inputs::validate_card_ids;
use crate::mcp::inputs::validate_deck_id;
use crate::mcp::inputs::validate_due_offset;
use crate::mcp::inputs::validate_limit;
use crate::mcp::views::CardAndNote;
use crate::mcp::views::CardList;
use crate::mcp::views::DueCardView;
use crate::mcp::views::DueCards;
use crate::mcp::views::card_view;
use crate::mcp::views::note_view;

impl RankiMcp {
    pub(super) fn due_cards_data(
        &self,
        input: &DueCardsInput,
    ) -> Result<Json<DueCards>, ToolError> {
        let limit = validate_limit(input.limit)?;
        let offset = validate_due_offset(input.offset)?;
        let now = now_or_default(input.now_secs)?;
        let store = self.store()?;
        if let Some(id) = input.deck_id {
            validate_deck_id(&store, id)?;
        }
        let requested = offset.saturating_add(limit).saturating_add(1);
        let query = input.deck_id.map_or_else(
            || DueCardsQuery::all(requested),
            |id| DueCardsQuery::deck(id, requested),
        );
        let fetched = store.due_cards(query, now)?;
        let (cards, next_offset, has_more) = page_items(fetched, offset, limit);
        let notes = if input.include_notes {
            cards
                .iter()
                .map(|card| store.note(card.note_id))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            (0..cards.len()).map(|_| None).collect()
        };
        Ok(Json(DueCards {
            cards: cards
                .iter()
                .zip(notes)
                .map(|(card, note)| DueCardView {
                    card: card_view(card),
                    note: note.as_ref().map(note_view),
                })
                .collect(),
            now_secs: now,
            next_offset,
            has_more,
        }))
    }

    pub(super) fn get_card_data(
        &self,
        input: &GetCardInput,
    ) -> Result<Json<CardAndNote>, ToolError> {
        let store = self.store()?;
        let card = store.card(input.id)?.ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "card {}",
                input.id
            )))
        })?;
        let note = store.note(card.note_id)?;
        Ok(Json(CardAndNote {
            card: Some(card_view(&card)),
            note: note.as_ref().map(note_view),
        }))
    }

    pub(super) fn get_cards_data(
        &self,
        input: &GetCardsInput,
    ) -> Result<Json<CardList>, ToolError> {
        validate_card_ids(&input.card_ids)?;
        let store = self.store()?;
        let cards = input
            .card_ids
            .iter()
            .map(|id| -> Result<CardAndNote, ToolError> {
                let card = store.card(*id)?;
                let note = match &card {
                    Some(existing) => store.note(existing.note_id)?,
                    None => None,
                };
                Ok(CardAndNote {
                    card: card.as_ref().map(card_view),
                    note: note.as_ref().map(note_view),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Json(CardList { cards }))
    }
}
