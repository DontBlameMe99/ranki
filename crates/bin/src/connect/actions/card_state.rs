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
    mutate_cards(store, params, now_secs, |card| {
        card.queue = if suspend {
            CardQueue::Suspended
        } else {
            ranki_model::restored_queue(card.card_type, card.due)
        };
    })?;
    Ok(json!(suspend))
}

pub fn change_deck(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_name = param_str(params, "deck")?;
    let decks = store.deck_list()?;
    let deck_id = find_deck_named(&decks, deck_name)
        .ok_or_else(|| format!("deck not found: {deck_name}"))?
        .id;
    let now_secs = store::now_secs()?;
    mutate_cards(store, params, now_secs, |card| {
        card.move_out_of_filtered_deck(deck_id);
    })?;
    Ok(Value::Null)
}

/// Applies `mutate` to each distinct existing card in `params`, skipping
/// ids with no card, then writes the batch back once.
#[expect(
    clippy::too_many_arguments,
    reason = "the batch takes its store, params, stamp, and mutation"
)]
fn mutate_cards(
    store: &mut Collection,
    params: &Value,
    now_secs: i64,
    mutate: impl Fn(&mut ranki_model::Card),
) -> Result<(), RpcError> {
    let mut cards = Vec::new();
    let mut seen = HashSet::new();
    for id in param_ids(params, "cards")? {
        if !seen.insert(id) {
            continue;
        }
        let Some(mut card) = store.card(id)? else {
            continue;
        };
        mutate(&mut card);
        cards.push(card);
    }
    store.update_cards(&cards, now_secs)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ranki_model::CardQueue;
    use ranki_model::CardType;
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    use serde_json::json;

    use crate::connect::test_support::add_card;
    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;
    use crate::store::now_secs;

    #[expect(
        clippy::too_many_arguments,
        reason = "the helper stamps every field the move tests vary"
    )]
    fn set_card_state(
        store: &mut ranki_storage::Collection,
        card_id: i64,
        original_deck_id: i64,
        card_type: CardType,
        queue: CardQueue,
        due: i64,
        original_due: i64,
    ) {
        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = original_deck_id;
        card.card_type = card_type;
        card.queue = queue;
        card.due = due;
        card.original_due = original_due;
        store.update_card(&card, now_secs().unwrap()).unwrap();
    }

    #[test]
    fn change_deck_restores_filtered_guest_state() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let home = store.create_deck("Home").unwrap();
        let target = store.create_deck("Target").unwrap();

        set_card_state(
            &mut store,
            card_id,
            home.id,
            CardType::New,
            CardQueue::New,
            7,
            4_321,
        );
        call(
            &mut store,
            "changeDeck",
            json!({"cards": [card_id], "deck": "Target"}),
        );
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.due, 4_321);
        assert_eq!(moved.original_due, 0);
        assert_eq!(moved.original_deck_id, 0);

        set_card_state(
            &mut store,
            card_id,
            0,
            CardType::New,
            CardQueue::New,
            99,
            555,
        );
        call(
            &mut store,
            "changeDeck",
            json!({"cards": [card_id], "deck": "Home"}),
        );
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, home.id);
        assert_eq!(moved.due, 99);
        assert_eq!(moved.original_due, 555);
        assert_eq!(moved.original_deck_id, 0);
    }

    #[test]
    fn change_deck_restores_preview_queue_from_restored_due() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let home = store.create_deck("Home").unwrap();
        store.create_deck("Target").unwrap();

        let cases = [
            (CardType::New, 7, 17, CardQueue::New),
            (CardType::Learning, 17, 1_700_000_000, CardQueue::Learning),
            (
                CardType::Learning,
                1_700_000_000,
                17,
                CardQueue::DayLearning,
            ),
            (CardType::Review, 7, 17, CardQueue::Review),
        ];
        for (card_type, due, original_due, expected) in cases {
            set_card_state(
                &mut store,
                card_id,
                home.id,
                card_type,
                CardQueue::Preview,
                due,
                original_due,
            );
            call(
                &mut store,
                "changeDeck",
                json!({"cards": [card_id], "deck": "Target"}),
            );
            let moved = store.card(card_id).unwrap().unwrap();
            assert_eq!(moved.due, original_due, "{card_type:?}");
            assert_eq!(moved.queue, expected, "{card_type:?} {original_due}");
            assert_eq!(moved.original_due, 0);
            assert_eq!(moved.original_deck_id, 0);
        }
    }

    #[test]
    fn change_deck_moves_to_empty_default_by_name() {
        let (_dir, mut store) = fixture();
        let home = store.create_deck("Home").unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: home.id,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        assert!(
            store
                .decks()
                .unwrap()
                .iter()
                .all(|deck| deck.id != ranki_model::DEFAULT_DECK_ID),
            "decks() hides the empty Default deck in this setup"
        );

        call(
            &mut store,
            "changeDeck",
            json!({"cards": [card_id], "deck": "Default"}),
        );
        assert_eq!(
            store.card(card_id).unwrap().unwrap().deck_id,
            ranki_model::DEFAULT_DECK_ID
        );
    }
}
