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
use crate::store::{now_secs, restored_queue};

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
        card.queue = restored_queue(&card);
        collection.update_card(&card, now_secs()?)?;
    }
    let (status, text) = unsuspend_status(card_id, unchanged);
    emit_status(json, &status, &text)
}

/// Forgets a card, keeping its counts unless `reset_counts` clears them.
#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "a card command takes its switches directly"
)]
pub fn forget_card(
    collection: &mut Collection,
    card_id: Id,
    reset_counts: bool,
    json: bool,
) -> CliResult<()> {
    load_card(collection, card_id)?;
    collection.forget_cards(&[card_id], reset_counts)?;
    emit_status(
        json,
        &json!({"action": "card-forget", "card_id": card_id, "reset_counts": reset_counts}),
        &format!("forgot\t{card_id}"),
    )
}

/// Reschedules a card to come due in `interval` days.
#[expect(
    clippy::too_many_arguments,
    reason = "a card command takes its switches directly"
)]
pub fn reschedule_card(
    collection: &mut Collection,
    card_id: Id,
    interval: i32,
    json: bool,
) -> CliResult<()> {
    load_card(collection, card_id)?;
    collection.reschedule_cards(&[card_id], interval)?;
    emit_status(
        json,
        &json!({"action": "card-reschedule", "card_id": card_id, "interval": interval}),
        &format!("rescheduled\t{card_id}\t{interval}"),
    )
}

/// Turns a card into a review card due on `date` (YYYY-MM-DD).
#[expect(
    clippy::too_many_arguments,
    reason = "a card command takes its switches directly"
)]
pub fn set_due_date(
    collection: &mut Collection,
    card_id: Id,
    date: &str,
    json: bool,
) -> CliResult<()> {
    load_card(collection, card_id)?;
    let target =
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| {
            CliError::Message(format!(
                "invalid date '{date}', expected YYYY-MM-DD"
            ))
        })?;
    let now = now_secs()?;
    let timing = collection.timing(now)?;
    let offset = collection.local_utc_offset(now)?;
    let due_day = ranki_storage::due_day_for_date(&timing, offset, target);
    collection.set_due_cards(&[card_id], due_day)?;
    emit_status(
        json,
        &json!({"action": "card-set-due-date", "card_id": card_id, "date": date, "due_day": due_day}),
        &format!("due\t{card_id}\t{due_day}"),
    )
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
            card.queue = restored_queue(&card);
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

    use super::move_card;

    use crate::cli::DeckRef;

    use crate::store::now_secs;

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
    fn forget_reschedule_and_set_due_write_the_expected_state() {
        use ranki_model::{CardType, RevLogKind};

        use super::{forget_card, reschedule_card, set_due_date};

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

        // Give the card review progress to clear.
        let mut card = store.card(card_id).unwrap().unwrap();
        card.card_type = CardType::Review;
        card.queue = ranki_model::CardQueue::Review;
        card.interval = 30;
        card.factor = 2_600;
        card.reps = 9;
        card.lapses = 3;
        card.due = 20_000;
        store.update_card(&card, now_secs().unwrap()).unwrap();

        forget_card(&mut store, card_id, false, true).unwrap();
        let forgotten = store.card(card_id).unwrap().unwrap();
        assert_eq!(forgotten.card_type, CardType::New);
        assert_eq!(forgotten.queue, ranki_model::CardQueue::New);
        assert_eq!(forgotten.interval, 0);
        assert_eq!(forgotten.factor, 0);
        // Plain forget keeps the counts. Reset progress clears them.
        assert_eq!((forgotten.reps, forgotten.lapses), (9, 3));
        forget_card(&mut store, card_id, true, true).unwrap();
        let reset = store.card(card_id).unwrap().unwrap();
        assert_eq!((reset.reps, reset.lapses), (0, 0));

        let day_before =
            i64::from(store.timing(now_secs().unwrap()).unwrap().days_elapsed);
        reschedule_card(&mut store, card_id, 14, true).unwrap();
        let rescheduled = store.card(card_id).unwrap().unwrap();
        assert_eq!(rescheduled.card_type, CardType::Review);
        assert_eq!(rescheduled.interval, 14);
        // A day rollover between the reads moves the expected due day by one.
        let day_after =
            i64::from(store.timing(now_secs().unwrap()).unwrap().days_elapsed);
        assert!(
            rescheduled.due == day_before + 14
                || rescheduled.due == day_after + 14,
            "due {} for days {day_before} to {day_after}",
            rescheduled.due
        );
        let today = day_after;

        set_due_date(&mut store, card_id, "2999-01-01", true).unwrap();
        let due_far = store.card(card_id).unwrap().unwrap();
        // A review card keeps its interval when its due date moves.
        assert_eq!(due_far.interval, 14);
        assert!(due_far.due > today + 14);

        let history = store.card_history(card_id, 10).unwrap();
        let kinds: Vec<RevLogKind> =
            history.iter().map(|log| log.kind).collect();
        assert_eq!(
            kinds,
            [
                RevLogKind::Manual,
                RevLogKind::Rescheduled,
                RevLogKind::Manual,
                RevLogKind::Manual,
            ]
        );
        assert!(history.iter().all(|log| log.ease == 0 && log.time_ms == 0));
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
}
