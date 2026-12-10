//! Due-card listing, card inspection, and card state changes.

use std::path::Path;

use ranki_model::CardQueue;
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
use crate::commands::shared::prune_media;
use crate::output::card_json;
use crate::output::emit_status;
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
    let card = load_card(collection, card_id)?;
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

fn load_card(
    collection: &Collection,
    card_id: Id,
) -> CliResult<ranki_model::Card> {
    collection
        .card(card_id)?
        .ok_or_else(|| CliError::Message(format!("card not found: {card_id}")))
}

const fn unsuspend_queue(card: &ranki_model::Card) -> CardQueue {
    match card.card_type {
        ranki_model::CardType::New => CardQueue::New,
        ranki_model::CardType::Learning | ranki_model::CardType::Relearning => {
            if ranki_model::Timing::is_unix_due(card.due) {
                CardQueue::Learning
            } else {
                CardQueue::DayLearning
            }
        }
        ranki_model::CardType::Review => CardQueue::Review,
    }
}

pub fn suspend_card(
    collection: &mut Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    let mut card = load_card(collection, card_id)?;
    card.queue = CardQueue::Suspended;
    collection.update_card(&card, now_secs()?)?;
    emit_status(
        json,
        &json!({"action": "card-suspend", "card_id": card_id}),
        &format!("suspended\t{card_id}"),
    )
}

fn unsuspend_status(card_id: Id, unchanged: bool) -> (Value, String) {
    if unchanged {
        (
            json!({"action": "card-unsuspend", "card_id": card_id, "unchanged": true}),
            format!("unchanged\t{card_id}"),
        )
    } else {
        (
            json!({"action": "card-unsuspend", "card_id": card_id}),
            format!("unsuspended\t{card_id}"),
        )
    }
}

pub fn unsuspend_card(
    collection: &mut Collection,
    card_id: Id,
    json: bool,
) -> CliResult<()> {
    let card = load_card(collection, card_id)?;
    let unchanged = card.queue != CardQueue::Suspended;
    if !unchanged {
        let mut card = card;
        card.queue = unsuspend_queue(&card);
        collection.update_card(&card, now_secs()?)?;
    }
    let (status, text) = unsuspend_status(card_id, unchanged);
    emit_status(json, &status, &text)
}

#[expect(
    clippy::too_many_arguments,
    reason = "moving takes the card, target deck, and output mode"
)]
pub fn move_card(
    collection: &mut Collection,
    card_id: Id,
    deck: &DeckRef,
    json: bool,
) -> CliResult<()> {
    let deck_id = resolve_deck(collection, deck)?;
    let mut card = load_card(collection, card_id)?;
    if card.original_deck_id != 0 {
        if card.original_due != 0 {
            card.due = card.original_due;
        }
        card.original_due = 0;
        if card.queue == CardQueue::Preview {
            card.queue = unsuspend_queue(&card);
        }
    }
    card.deck_id = deck_id;
    card.original_deck_id = 0;
    collection.update_card(&card, now_secs()?)?;
    emit_status(
        json,
        &json!({"action": "card-move", "card_id": card_id, "deck_id": deck_id}),
        &format!("moved\t{card_id}\t{deck_id}"),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a delete needs its card, the media folder, and the output mode"
)]
pub fn delete_card(
    collection: &mut Collection,
    card_id: Id,
    media_dir: &Path,
    json: bool,
) -> CliResult<()> {
    let card = load_card(collection, card_id)?;
    let fields = collection
        .note(card.note_id)?
        .map(|note| note.fields)
        .unwrap_or_default();
    collection.remove_card(card_id)?;
    prune_media(collection, media_dir, &fields);
    emit_status(
        json,
        &json!({"action": "card-delete", "card_id": card_id}),
        &format!("deleted\t{card_id}"),
    )
}

#[cfg(test)]
mod tests {
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    use ranki_storage::Collection;

    use super::delete_card;
    use super::move_card;
    use super::suspend_card;
    use super::unsuspend_card;
    use super::unsuspend_queue;
    use super::unsuspend_status;
    use crate::cli::DeckRef;
    use crate::output::card_json;
    use crate::store::now_secs;

    #[test]
    fn unsuspend_restores_day_learning_queue() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];

        let template = store.card(card_id).unwrap().unwrap();
        let unix_due = 1_700_000_000_i64;
        let day_due = 20_i64;
        let queue_for = |card_type, due| {
            let mut card = template.clone();
            card.card_type = card_type;
            card.due = due;
            unsuspend_queue(&card)
        };
        assert_eq!(
            queue_for(ranki_model::CardType::New, day_due),
            ranki_model::CardQueue::New
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Learning, unix_due),
            ranki_model::CardQueue::Learning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Learning, day_due),
            ranki_model::CardQueue::DayLearning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Relearning, unix_due),
            ranki_model::CardQueue::Learning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Relearning, day_due),
            ranki_model::CardQueue::DayLearning
        );
        assert_eq!(
            queue_for(ranki_model::CardType::Review, day_due),
            ranki_model::CardQueue::Review
        );

        let mut card = store.card(card_id).unwrap().unwrap();
        card.card_type = ranki_model::CardType::Learning;
        card.queue = ranki_model::CardQueue::Suspended;
        card.due = day_due;
        store.update_card(&card, now_secs().unwrap()).unwrap();
        unsuspend_card(&mut store, card_id, true).unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::DayLearning
        );
    }

    fn set_preview_card(
        store: &mut Collection,
        card_id: i64,
        (original_deck_id, card_type, due): (i64, ranki_model::CardType, i64),
    ) {
        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = original_deck_id;
        card.card_type = card_type;
        card.queue = ranki_model::CardQueue::Preview;
        card.due = due;
        card.original_due = 0;
        store.update_card(&card, now_secs().unwrap()).unwrap();
    }

    #[test]
    fn card_mutations_update_queue_deck_and_delete_state() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let media_dir = directory.path().join("collection.media");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        let note_id = store.card(card_id).unwrap().unwrap().note_id;

        suspend_card(&mut store, card_id, true).unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Suspended
        );
        unsuspend_card(&mut store, card_id, true).unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::New
        );

        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = ranki_model::DEFAULT_DECK_ID;
        store.update_card(&card, now_secs().unwrap()).unwrap();
        let other = store.create_deck("Other").unwrap();
        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("other".to_owned()),
            true,
        )
        .unwrap();
        assert_eq!(store.card(card_id).unwrap().unwrap().deck_id, other.id);

        assert_eq!(store.card(card_id).unwrap().unwrap().original_deck_id, 0);
        let card = store.card(card_id).unwrap().unwrap();
        let due = card_json(card.id, Some((card.deck_id, card.due)), None);
        assert_eq!(due["card_id"], card.id);
        assert_eq!(due["deck_id"], card.deck_id);
        assert_eq!(due["due"], card.due);

        delete_card(&mut store, card_id, &media_dir, true).unwrap();
        assert!(store.card(card_id).unwrap().is_none());
        assert!(store.note(note_id).unwrap().is_none());
    }

    #[test]
    fn unsuspend_card_preserves_non_suspended_queues() {
        let (status, text) = unsuspend_status(7, true);
        assert_eq!(
            status,
            serde_json::json!({
                "action": "card-unsuspend",
                "card_id": 7,
                "unchanged": true
            })
        );
        assert_eq!(text, "unchanged\t7");

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];

        for queue in [
            ranki_model::CardQueue::New,
            ranki_model::CardQueue::Learning,
            ranki_model::CardQueue::Review,
            ranki_model::CardQueue::DayLearning,
            ranki_model::CardQueue::Preview,
            ranki_model::CardQueue::Buried,
            ranki_model::CardQueue::ManuallyBuried,
        ] {
            let mut card = store.card(card_id).unwrap().unwrap();
            card.card_type = ranki_model::CardType::Review;
            card.queue = queue;
            card.due = 123;
            store.update_card(&card, 9_000_000_000).unwrap();
            let before = store.card(card_id).unwrap().unwrap();

            unsuspend_card(&mut store, card_id, true).unwrap();

            assert_eq!(
                store.card(card_id).unwrap().unwrap(),
                before,
                "{queue:?}"
            );
        }
    }

    #[test]
    fn card_move_restores_original_due_only_for_filtered_cards() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        let home = store.create_deck("Home").unwrap();
        let target = store.create_deck("Target").unwrap();

        let mut card = store.card(card_id).unwrap().unwrap();
        card.original_deck_id = home.id;
        card.due = 7;
        card.original_due = 4_321;
        store.update_card(&card, now_secs().unwrap()).unwrap();

        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("target".to_owned()),
            true,
        )
        .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.due, 4_321);
        assert_eq!(moved.original_due, 0);
        assert_eq!(moved.original_deck_id, 0);

        let mut card = moved;
        card.original_deck_id = 0;
        card.due = 99;
        card.original_due = 555;
        store.update_card(&card, now_secs().unwrap()).unwrap();

        move_card(&mut store, card_id, &DeckRef::Name("home".to_owned()), true)
            .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, home.id);
        assert_eq!(moved.due, 99);
        assert_eq!(moved.original_due, 555);
        assert_eq!(moved.original_deck_id, 0);

        let mut card = moved;
        card.original_deck_id = home.id;
        card.due = 123;
        card.original_due = 0;
        store.update_card(&card, now_secs().unwrap()).unwrap();

        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("target".to_owned()),
            true,
        )
        .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.due, 123);
        assert_eq!(moved.original_due, 0);
        assert_eq!(moved.original_deck_id, 0);
    }

    #[test]
    fn card_move_restores_study_queue_for_filtered_preview_cards() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        let home = store.create_deck("Home").unwrap();
        let target = store.create_deck("Target").unwrap();

        set_preview_card(
            &mut store,
            card_id,
            (home.id, ranki_model::CardType::New, 17),
        );
        move_card(
            &mut store,
            card_id,
            &DeckRef::Name("target".to_owned()),
            true,
        )
        .unwrap();
        let moved = store.card(card_id).unwrap().unwrap();
        assert_eq!(moved.deck_id, target.id);
        assert_eq!(moved.original_deck_id, 0);
        assert_eq!(moved.queue, ranki_model::CardQueue::New);

        let cases = [
            (
                ranki_model::CardType::Learning,
                1_700_000_000_i64,
                ranki_model::CardQueue::Learning,
            ),
            (
                ranki_model::CardType::Learning,
                17,
                ranki_model::CardQueue::DayLearning,
            ),
            (
                ranki_model::CardType::Review,
                17,
                ranki_model::CardQueue::Review,
            ),
        ];
        for (card_type, due, expected) in cases {
            set_preview_card(&mut store, card_id, (home.id, card_type, due));
            move_card(
                &mut store,
                card_id,
                &DeckRef::Name("target".to_owned()),
                true,
            )
            .unwrap();
            assert_eq!(
                store.card(card_id).unwrap().unwrap().queue,
                expected,
                "{card_type:?} {due}"
            );
        }
    }

    #[test]
    fn card_move_keeps_preview_queue_for_cards_in_their_home_deck() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("collection.anki2");
        let mut store = Collection::create(&path).unwrap();
        let _ = store
            .add_note(&NewNote {
                model_id: ranki_model::DEFAULT_MODEL_ID,
                deck_id: ranki_model::DEFAULT_DECK_ID,
                fields: vec!["front".to_owned(), "back".to_owned()],
                tags: Vec::new(),
            })
            .unwrap();
        let card_id = store.find_cards("").unwrap()[0];
        store.create_deck("Home").unwrap();

        set_preview_card(
            &mut store,
            card_id,
            (0, ranki_model::CardType::Review, 17),
        );
        move_card(&mut store, card_id, &DeckRef::Name("home".to_owned()), true)
            .unwrap();
        assert_eq!(
            store.card(card_id).unwrap().unwrap().queue,
            ranki_model::CardQueue::Preview
        );
    }
}
