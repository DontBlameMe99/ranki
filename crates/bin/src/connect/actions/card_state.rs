//! Actions that rewrite the queue or deck of a batch of cards.

use std::collections::HashSet;

use ranki_model::CardQueue;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::connect::params::param_ids;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::store;
use crate::store::find_deck_named;

pub fn set_suspended(
    store: &mut Collection,
    params: &Value,
    suspend: bool,
) -> Result<Value, RpcError> {
    let now_secs = store::now_secs()?;
    let mut cards = Vec::new();
    let mut seen = HashSet::new();
    for id in param_ids(params, "cards")? {
        if !seen.insert(id) {
            continue;
        }
        let Some(mut card) = store.card(id)? else {
            continue;
        };
        card.queue = if suspend {
            CardQueue::Suspended
        } else {
            store::restored_queue(&card)
        };
        cards.push(card);
    }
    store.update_cards(&cards, now_secs)?;
    Ok(json!(suspend))
}

pub fn change_deck(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_name = param_str(params, "deck")?;
    let decks = store.decks()?;
    let deck = find_deck_named(&decks, deck_name)
        .ok_or_else(|| format!("deck not found: {deck_name}"))?;
    let now_secs = store::now_secs()?;
    let mut cards = Vec::new();
    let mut seen = HashSet::new();
    for id in param_ids(params, "cards")? {
        if !seen.insert(id) {
            continue;
        }
        let Some(mut card) = store.card(id)? else {
            continue;
        };
        card.deck_id = deck.id;
        card.original_deck_id = 0;
        cards.push(card);
    }
    store.update_cards(&cards, now_secs)?;
    Ok(Value::Null)
}
