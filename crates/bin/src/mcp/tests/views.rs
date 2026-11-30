//! Output projections over stored records.

use ranki_model::Store;
use serde_json::json;

use super::add_card;
use super::mcp_server;
use crate::mcp::views::card_view;

#[test]
fn queue_mapping_follows_the_stored_queue() {
    let (_directory, server) = mcp_server();
    let card_id = add_card(&server, "Queue");
    let mut card = server
        .store()
        .unwrap_or_else(|_| panic!("store lock poisoned"))
        .card(card_id)
        .unwrap()
        .unwrap();
    for (queue, expected) in [
        (ranki_model::CardQueue::New, "new"),
        (ranki_model::CardQueue::Learning, "learning"),
        (ranki_model::CardQueue::Review, "review"),
        (ranki_model::CardQueue::DayLearning, "day_learning"),
        (ranki_model::CardQueue::Suspended, "suspended"),
        (ranki_model::CardQueue::Buried, "buried"),
        (ranki_model::CardQueue::ManuallyBuried, "buried"),
        (ranki_model::CardQueue::Preview, "preview"),
    ] {
        card.queue = queue;
        let value = serde_json::to_value(card_view(&card)).unwrap();
        assert_eq!(value["queue"], json!(expected));
    }
}
