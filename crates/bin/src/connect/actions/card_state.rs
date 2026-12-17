use std::collections::HashSet;

use ranki_model::CardQueue;
use ranki_model::Id;
use ranki_model::Store;
use serde_json::Value;
use serde_json::json;

use crate::connect::dispatch::ActionContext;
use crate::connect::params::param_ids;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::store;
use crate::store::find_deck_named;

#[derive(Clone, Copy)]
enum CardMutation {
    Suspension(bool),
    MoveToDeck(Id),
}

impl CardMutation {
    fn apply(&self, card: &mut ranki_model::Card) {
        match self {
            Self::Suspension(true) => card.queue = CardQueue::Suspended,
            Self::Suspension(false) => {
                card.queue =
                    ranki_model::restored_queue(card.card_type, card.due);
            }
            Self::MoveToDeck(deck_id) => {
                card.move_out_of_filtered_deck(*deck_id);
            }
        }
    }
}

pub fn set_suspended(
    ctx: &mut ActionContext<'_>,
    params: &Value,
    suspend: bool,
) -> Result<Value, RpcError> {
    mutate_cards(ctx, params, CardMutation::Suspension(suspend))?;
    Ok(json!(suspend))
}

pub fn change_deck(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let deck_name = param_str(params, "deck")?;
    let decks = ctx.store.deck_list()?;
    let deck_id = find_deck_named(&decks, deck_name)
        .ok_or_else(|| format!("deck not found: {deck_name}"))?
        .id;
    mutate_cards(ctx, params, CardMutation::MoveToDeck(deck_id))?;
    Ok(Value::Null)
}

fn mutate_cards(
    ctx: &mut ActionContext<'_>,
    params: &Value,
    mutation: CardMutation,
) -> Result<(), RpcError> {
    let now_secs = store::now_secs()?;
    let mut cards = Vec::new();
    let mut seen = HashSet::new();
    for id in param_ids(params, "cards")? {
        if !seen.insert(id) {
            continue;
        }
        let Some(mut card) = ctx.store.card(id)? else {
            continue;
        };
        mutation.apply(&mut card);
        cards.push(card);
    }
    ctx.store.update_cards(&cards, now_secs)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ranki_model::CardQueue;
    use ranki_model::CardType;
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
}
