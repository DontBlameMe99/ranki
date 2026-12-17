use std::collections::HashMap;

use ranki_model::CardQueue;
use ranki_model::DueCardsQuery;
use ranki_model::Id;
use ranki_model::Store;
use serde_json::Value;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::StoreContext;
use crate::output::FieldDetails;
use crate::output::OutputFormat;
use crate::output::card_json;
use crate::output::field_details;
use crate::output::model_fields_map;
use crate::output::print_fields;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::deck_by_id;
use crate::store::model_by_id;
use crate::store::now_secs;

#[derive(Debug, clap::Args)]
pub struct DueArgs {
    /// Deck id or name; omit to show all decks.
    #[arg(long, value_name = "ID_OR_NAME")]
    pub deck: Option<DeckRef>,
    /// Maximum number of cards to show (default: 20).
    #[arg(long, value_name = "N", value_parser = crate::cli::parse_limit)]
    pub limit: Option<usize>,
    /// Include each card's note fields.
    #[arg(long)]
    pub long: bool,
}

impl DueArgs {
    pub fn run(self, ctx: &StoreContext<'_>) -> CliResult<()> {
        let deck_id = self
            .deck
            .as_ref()
            .map(|selected| ctx.resolve_deck(selected))
            .transpose()?;
        let limit = self.limit.unwrap_or(20);
        let query = deck_id.map_or_else(
            || DueCardsQuery::all(limit),
            |id| DueCardsQuery::deck(id, limit),
        );
        let cards = ctx.collection.due_cards(query, now_secs()?)?;
        let ids = cards.iter().map(|card| card.id).collect::<Vec<_>>();
        let details = if self.long {
            Some(field_details(ctx.collection, &ids)?)
        } else {
            None
        };
        if matches!(ctx.output, OutputFormat::Json) {
            let rows = due_rows(&cards, details.as_ref());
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
}

fn due_rows(
    cards: &[ranki_model::Card],
    details: Option<&HashMap<Id, FieldDetails>>,
) -> Vec<serde_json::Value> {
    cards
        .iter()
        .map(|card| {
            card_json(
                card.id,
                Some((card.deck_id, card.due, card.queue)),
                details.and_then(|all| all.get(&card.id)),
            )
        })
        .collect()
}

pub fn print_card(ctx: &StoreContext<'_>, card_id: Id) -> CliResult<()> {
    let card = load_card(ctx, card_id)?;
    let note = ctx.collection.note(card.note_id)?.ok_or_else(|| {
        CliError::Message(format!("note not found: {}", card.note_id))
    })?;
    let deck = deck_by_id(ctx.collection, card.deck_id)?;
    let model = model_by_id(ctx.collection, note.model_id)?;
    if matches!(ctx.output, OutputFormat::Json) {
        let fields = model_fields_map(&model, &note);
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
    ctx: &StoreContext<'_>,
    card_id: Id,
) -> CliResult<ranki_model::Card> {
    ctx.collection
        .card(card_id)?
        .ok_or_else(|| CliError::Message(format!("card not found: {card_id}")))
}

pub fn suspend_card(ctx: &mut StoreContext<'_>, card_id: Id) -> CliResult<()> {
    let mut card = load_card(ctx, card_id)?;
    card.queue = CardQueue::Suspended;
    ctx.collection.update_card(&card, now_secs()?)?;
    ctx.emit_status(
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
    ctx: &mut StoreContext<'_>,
    card_id: Id,
) -> CliResult<()> {
    let card = load_card(ctx, card_id)?;
    let unchanged = card.queue != CardQueue::Suspended;
    if !unchanged {
        let mut card = card;
        card.queue = ranki_model::restored_queue(card.card_type, card.due);
        ctx.collection.update_card(&card, now_secs()?)?;
    }
    let (status, text) = unsuspend_status(card_id, unchanged);
    ctx.emit_status(&status, &text)
}

pub fn forget_card(
    ctx: &mut StoreContext<'_>,
    card_id: Id,
    reset_counts: bool,
) -> CliResult<()> {
    load_card(ctx, card_id)?;
    ctx.collection.forget_cards(&[card_id], reset_counts)?;
    ctx.emit_status(
        &json!({"action": "card-forget", "card_id": card_id, "reset_counts": reset_counts}),
        &format!("forgot\t{card_id}"),
    )
}

pub fn reschedule_card(
    ctx: &mut StoreContext<'_>,
    card_id: Id,
    interval: i32,
) -> CliResult<()> {
    load_card(ctx, card_id)?;
    ctx.collection.reschedule_cards(&[card_id], interval)?;
    ctx.emit_status(
        &json!({"action": "card-reschedule", "card_id": card_id, "interval": interval}),
        &format!("rescheduled\t{card_id}\t{interval}"),
    )
}

pub fn set_due_date(
    ctx: &mut StoreContext<'_>,
    card_id: Id,
    date: &str,
) -> CliResult<()> {
    load_card(ctx, card_id)?;
    let target =
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| {
            CliError::Message(format!(
                "invalid date '{date}', expected YYYY-MM-DD"
            ))
        })?;
    let now = now_secs()?;
    let timing = ctx.collection.timing(now)?;
    let offset = ctx.collection.local_utc_offset(now)?;
    let due_day = ranki_storage::due_day_for_date(&timing, offset, target);
    ctx.collection.set_due_cards(&[card_id], due_day)?;
    ctx.emit_status(
        &json!({"action": "card-set-due-date", "card_id": card_id, "date": date, "due_day": due_day}),
        &format!("due\t{card_id}\t{due_day}"),
    )
}

pub fn move_card(
    ctx: &mut StoreContext<'_>,
    card_id: Id,
    deck: &DeckRef,
) -> CliResult<()> {
    let deck_id = ctx.resolve_deck(deck)?;
    let mut card = load_card(ctx, card_id)?;
    card.move_out_of_filtered_deck(deck_id);
    ctx.collection.update_card(&card, now_secs()?)?;
    ctx.emit_status(
        &json!({"action": "card-move", "card_id": card_id, "deck_id": deck_id}),
        &format!("moved\t{card_id}\t{deck_id}"),
    )
}

pub fn delete_card(ctx: &mut StoreContext<'_>, card_id: Id) -> CliResult<()> {
    let card = load_card(ctx, card_id)?;
    let fields = ctx
        .collection
        .note(card.note_id)?
        .map_or_default(|note| note.fields);
    ctx.collection.remove_card(card_id)?;
    ctx.prune_media(&fields);
    ctx.emit_status(
        &json!({"action": "card-delete", "card_id": card_id}),
        &format!("deleted\t{card_id}"),
    )
}

#[cfg(test)]
mod tests {
    use ranki_model::NewNote;
    use ranki_model::Store as _;
    use ranki_storage::Collection;

    use std::path::Path;

    use crate::commands::StoreContext;
    use crate::output::OutputFormat;
    use crate::store::now_secs;

    fn json_context<'a>(
        collection: &'a mut Collection,
        scheduler: &'a ranki_core::FsrsScheduler,
    ) -> StoreContext<'a> {
        StoreContext {
            collection,
            media_dir: Path::new("unused-media"),
            scheduler,
            math_syntax: ranki_model::MathSyntax::Latex,
            output: OutputFormat::Json,
        }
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

        let mut card = store.card(card_id).unwrap().unwrap();
        card.card_type = CardType::Review;
        card.queue = ranki_model::CardQueue::Review;
        card.interval = 30;
        card.factor = 2_600;
        card.reps = 9;
        card.lapses = 3;
        card.due = 20_000;
        store.update_card(&card, now_secs().unwrap()).unwrap();
        let scheduler =
            ranki_core::from_settings(&ranki_model::Settings::default());
        let mut ctx = json_context(&mut store, &scheduler);

        forget_card(&mut ctx, card_id, false).unwrap();
        let forgotten = ctx.collection.card(card_id).unwrap().unwrap();
        assert_eq!(forgotten.card_type, CardType::New);
        assert_eq!(forgotten.queue, ranki_model::CardQueue::New);
        assert_eq!(forgotten.interval, 0);
        assert_eq!(forgotten.factor, 0);
        assert_eq!((forgotten.reps, forgotten.lapses), (9, 3));
        forget_card(&mut ctx, card_id, true).unwrap();
        let reset = ctx.collection.card(card_id).unwrap().unwrap();
        assert_eq!((reset.reps, reset.lapses), (0, 0));

        let day_before = i64::from(
            ctx.collection
                .timing(now_secs().unwrap())
                .unwrap()
                .days_elapsed,
        );
        reschedule_card(&mut ctx, card_id, 14).unwrap();
        let rescheduled = ctx.collection.card(card_id).unwrap().unwrap();
        assert_eq!(rescheduled.card_type, CardType::Review);
        assert_eq!(rescheduled.interval, 14);
        let day_after = i64::from(
            ctx.collection
                .timing(now_secs().unwrap())
                .unwrap()
                .days_elapsed,
        );
        assert!(
            rescheduled.due == day_before + 14
                || rescheduled.due == day_after + 14,
            "due {} for days {day_before} to {day_after}",
            rescheduled.due
        );
        let today = day_after;

        set_due_date(&mut ctx, card_id, "2999-01-01").unwrap();
        let due_far = ctx.collection.card(card_id).unwrap().unwrap();
        assert_eq!(due_far.interval, 14);
        assert!(due_far.due > today + 14);

        let history = ctx.collection.card_history(card_id, 10).unwrap();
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
}
