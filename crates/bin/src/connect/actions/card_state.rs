//! Actions that rewrite the queue or deck of a batch of cards.

use std::collections::HashSet;

use ranki_model::Card;
use ranki_model::CardQueue;
use ranki_model::CardType;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::connect::params::find_deck;
use crate::connect::params::param_ids;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::store;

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
            queue_for(&card)
        };
        cards.push(card);
    }
    store.update_cards(&cards, now_secs)?;
    Ok(json!(suspend))
}

const fn queue_for(card: &Card) -> CardQueue {
    match card.card_type {
        CardType::New => CardQueue::New,
        CardType::Review => CardQueue::Review,
        CardType::Learning | CardType::Relearning => {
            if ranki_model::Timing::is_unix_due(card.due) {
                CardQueue::Learning
            } else {
                CardQueue::DayLearning
            }
        }
    }
}

pub fn change_deck(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_name = param_str(params, "deck")?;
    let decks = store.decks()?;
    let deck = find_deck(&decks, deck_name)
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

#[cfg(test)]
mod tests {
    use ranki_model::Store;
    use serde_json::json;

    use crate::connect::test_support::add_card;
    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;
    use crate::store;

    #[test]
    fn suspend_and_unsuspend_change_the_queue() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        assert_eq!(
            call(
                &mut store,
                "suspend",
                json!({"cards": [card_id], "suspend": true})
            ),
            json!(true)
        );
        assert_eq!(store.card(card_id).unwrap().unwrap().queue.code(), -1);
        assert_eq!(
            call(&mut store, "unsuspend", json!({"cards": [card_id]})),
            json!(null)
        );
        assert_eq!(store.card(card_id).unwrap().unwrap().queue.code(), 0);
    }

    #[test]
    fn change_deck_moves_the_card() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let deck_id = call(&mut store, "createDeck", json!({"deck": "Other"}))
            .as_i64()
            .unwrap();
        assert_eq!(
            call(
                &mut store,
                "changeDeck",
                json!({"cards": [card_id], "deck": "Other"})
            ),
            json!(null)
        );
        assert_eq!(store.card(card_id).unwrap().unwrap().deck_id, deck_id);
    }

    #[test]
    fn suspend_skips_missing_card_ids() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        assert_eq!(
            call(
                &mut store,
                "suspend",
                json!({"cards": [999, card_id, card_id]})
            ),
            json!(true)
        );
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Suspended
        );
    }

    #[test]
    fn change_deck_skips_missing_card_ids() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let deck_id = call(&mut store, "createDeck", json!({"deck": "Other"}))
            .as_i64()
            .unwrap();
        assert_eq!(
            call(
                &mut store,
                "changeDeck",
                json!({"cards": [999, card_id, card_id], "deck": "Other"})
            ),
            json!(null)
        );
        assert_eq!(store.card(card_id).unwrap().unwrap().deck_id, deck_id);
    }

    #[test]
    fn unsuspend_restores_learning_queue_from_the_due_value() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let mut card = store.card(card_id).unwrap().unwrap();
        card.card_type = ranki_model::CardType::Learning;
        card.queue = ranki_model::CardQueue::Learning;
        card.due = 1_700_000_100;
        card.left = 2;
        store
            .update_card(&card, store::now_secs().unwrap())
            .unwrap();

        call(&mut store, "suspend", json!({"cards": [card_id]}));
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Suspended
        );
        call(&mut store, "unsuspend", json!({"cards": [card_id]}));
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Learning
        );

        let mut day_card = store.card(card_id).unwrap().unwrap();
        day_card.due = 12;
        store
            .update_card(&day_card, store::now_secs().unwrap() + 1)
            .unwrap();
        call(&mut store, "suspend", json!({"cards": [card_id]}));
        call(&mut store, "unsuspend", json!({"cards": [card_id]}));
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::DayLearning
        );
        assert_eq!(store.review_history().unwrap().len(), 0);
    }

    #[test]
    fn answering_a_suspended_card_creates_no_log() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        call(&mut store, "suspend", json!({"cards": [card_id]}));
        let result = call(
            &mut store,
            "answerCards",
            json!({"answers": [{"cardId": card_id, "ease": 3}]}),
        );
        assert_eq!(result, json!([false]));
        assert_eq!(store.review_history().unwrap().len(), 0);
    }
}
