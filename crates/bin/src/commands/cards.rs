//! Due-card listing and card inspection.

use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::decks::deck_by_id;
use crate::commands::decks::resolve_deck;
use crate::output::card_json;
use crate::output::field_details;
use crate::output::print_fields;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::now_secs;

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "due output takes selection, paging, and output-format switches"
)]
pub fn print_due(
    collection: &Collection,
    deck: Option<&DeckRef>,
    limit: Option<usize>,
    long: bool,
    json: bool,
) -> CliResult<()> {
    let deck_id = deck
        .map(|selected| resolve_deck(collection, selected))
        .transpose()?;
    let cards =
        collection.due_cards(deck_id, limit.unwrap_or(20), now_secs()?)?;
    let ids = cards.iter().map(|card| card.id).collect::<Vec<_>>();
    let details = if long {
        Some(field_details(collection, &ids)?)
    } else {
        None
    };
    if json {
        let rows = cards
            .iter()
            .map(|card| {
                card_json(
                    card.id,
                    Some((card.deck_id, card.due)),
                    details.as_ref().and_then(|all| all.get(&card.id)),
                )
            })
            .collect::<Vec<_>>();
        return write_json(&json!({"cards": rows}));
    }
    for card in &cards {
        write_line(format_args!(
            "{}\t{}\t{}",
            card.id, card.deck_id, card.due
        ))?;
        print_fields(details.as_ref().and_then(|all| all.get(&card.id)))?;
    }
    Ok(())
}

pub fn print_card(
    collection: &Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    let card = collection.card(card_id)?.ok_or_else(|| {
        CliError::Message(format!("card not found: {card_id}"))
    })?;
    let note = collection.note(card.note_id)?.ok_or_else(|| {
        CliError::Message(format!("note not found: {}", card.note_id))
    })?;
    let deck = deck_by_id(collection, card.deck_id)?;
    let model = collection
        .models()?
        .into_iter()
        .find(|model| model.id == note.model_id)
        .ok_or_else(|| {
            CliError::Message(format!("model not found: {}", note.model_id))
        })?;
    if json {
        let fields = model
            .fields
            .iter()
            .zip(&note.fields)
            .map(|(name, value)| (name.clone(), json!(value)))
            .collect::<serde_json::Map<String, Value>>();
        return write_json(&json!({
            "card": {
                "card_id": card.id,
                "note_id": card.note_id,
                "deck_id": card.deck_id,
                "ordinal": card.ordinal,
                "due": card.due
            },
            "deck": {"id": deck.id, "name": deck.name},
            "note": {
                "id": note.id,
                "model_id": note.model_id,
                "model": model.name,
                "modified": note.modified
            },
            "fields": fields
        }));
    }
    write_line(format_args!(
        "card\t{}\tnote\t{}\tdeck\t{}\tordinal\t{}\tdue\t{}",
        card.id, card.note_id, card.deck_id, card.ordinal, card.due
    ))?;
    write_line(format_args!("deck\t{}\t{}", deck.id, deck.name))?;
    write_line(format_args!(
        "note\t{}\tmodel\t{}\t{}\tmodified\t{}",
        note.id, model.id, model.name, note.modified
    ))?;
    for (name, value) in model.fields.iter().zip(&note.fields) {
        write_line(format_args!("field\t{name}\t{value}"))?;
    }
    Ok(())
}
