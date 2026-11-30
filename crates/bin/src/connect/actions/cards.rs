//! Card actions: searching, describing, and answering cards.

use ranki_core::FsrsScheduler;
use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::Note;
use ranki_model::NoteModel;
use ranki_model::Rating;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::connect::params::member;
use crate::connect::params::param_ids;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::store;
use crate::store::answer_card;

pub fn find_cards(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    Ok(json!(store.find_cards(param_str(params, "query")?)?))
}

fn field_values(
    model: Option<&NoteModel>,
    note: Option<&Note>,
) -> Map<String, Value> {
    let Some(entry) = model else {
        return Map::new();
    };
    let Some(record) = note else {
        return Map::new();
    };
    let mut fields = Map::new();
    for (ord, (name, value)) in
        entry.fields.iter().zip(record.fields.iter()).enumerate()
    {
        let order = i64::try_from(ord).unwrap_or_default();
        fields.insert(name.clone(), json!({"value": value, "order": order}));
    }
    fields
}

#[expect(
    clippy::too_many_arguments,
    reason = "card info needs the store, id and cached lookups"
)]
fn card_info(
    store: &Collection,
    id: Id,
    decks: &[Deck],
    models: &[NoteModel],
) -> Result<Value, RpcError> {
    let Some(card) = store.card(id)? else {
        return Ok(json!({}));
    };
    let note = store.note(card.note_id)?;
    let model = note
        .as_ref()
        .and_then(|entry| models.iter().find(|item| item.id == entry.model_id));
    let deck = decks.iter().find(|entry| entry.id == card.deck_id);
    let question = note
        .as_ref()
        .and_then(|entry| entry.fields.first())
        .cloned()
        .unwrap_or_default();
    let answer = note
        .as_ref()
        .map_or(String::new(), |entry| entry.fields.join(" / "));
    Ok(json!({
        "cardId": card.id,
        "fields": field_values(model, note.as_ref()),
        "fieldOrder": model.map_or_else(Vec::new, |entry| entry.fields.clone()),
        "question": question,
        "answer": answer,
        "modelName": model.map_or(String::new(), |entry| entry.name.clone()),
        "ord": card.ordinal,
        "deckName": deck.map_or(String::new(), |entry| entry.name.clone()),
        "css": model.map_or(String::new(), |entry| entry.css.clone()),
        "factor": card.factor,
        "interval": card.interval,
        "note": card.note_id,
        "type": card.card_type.code(),
        "queue": card.queue.code(),
        "due": card.due,
        "reps": card.reps,
        "lapses": card.lapses,
        "left": card.left,
        "mod": card.modified,
    }))
}

pub fn cards_info(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "cards")?;
    let decks = store.decks()?;
    let models = store.models()?;
    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        result.push(card_info(store, id, &decks, &models)?);
    }
    Ok(json!(result))
}

pub fn answer_cards(
    store: &mut Collection,
    params: &Value,
    scheduler: &FsrsScheduler,
) -> Result<Value, RpcError> {
    let answers = member(params, "answers")?
        .as_array()
        .ok_or("invalid parameter: answers")?;
    let mut pending = Vec::with_capacity(answers.len());
    for answer in answers {
        let card_id = member(answer, "cardId")?
            .as_i64()
            .ok_or("invalid parameter: cardId")?;
        let ease = member(answer, "ease")?
            .as_i64()
            .and_then(|ease| u8::try_from(ease).ok())
            .and_then(Rating::from_code)
            .ok_or("invalid parameter: ease")?;
        pending.push((card_id, ease));
    }
    let now = store::now_secs()?;
    let mut result = Vec::with_capacity(pending.len());
    for (card_id, ease) in pending {
        let card = store.card(card_id)?;
        if card.is_none_or(|entry| !entry.queue.is_due()) {
            result.push(false);
            continue;
        }
        answer_card(store, card_id, ease, now, scheduler, 0)?;
        result.push(true);
    }
    Ok(json!(result))
}

#[cfg(test)]
mod tests {
    use ranki_model::MathSyntax;
    use ranki_model::Rating;
    use ranki_model::Store;
    use serde_json::json;

    use crate::connect::dispatch::dispatch;
    use crate::connect::test_support::add_card;
    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::media;
    use crate::connect::test_support::note;
    use crate::connect::test_support::scheduler;
    use crate::store;
    use crate::store::answer_card;

    #[test]
    fn find_cards_matches_fields() {
        let (_dir, mut store) = fixture();
        let id = add_card(&mut store);
        assert_eq!(
            call(&mut store, "findCards", json!({"query": "Question"})),
            json!([store
                .find_cards("Question")
                .unwrap()
                .first()
                .copied()
                .unwrap()])
        );
        assert!(id > 0, "id was {id}");
    }

    #[test]
    fn cards_info_returns_objects_for_existing_and_missing_cards() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let info =
            call(&mut store, "cardsInfo", json!({"cards": [card_id, 999]}));
        let entries = info.as_array().unwrap();
        assert_eq!(entries[1], json!({}));
        assert_eq!(entries[0]["cardId"], json!(card_id));
        assert_eq!(entries[0]["deckName"], json!("Default"));
        assert_eq!(entries[0]["fields"]["Front"]["value"], json!("Question"));
    }

    #[test]
    fn answer_cards_reports_which_cards_existed() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        assert_eq!(
            call(
                &mut store,
                "answerCards",
                json!({"answers": [
                    {"cardId": card_id, "ease": 3}, {"cardId": 999, "ease": 3}
                ]})
            ),
            json!([true, false])
        );
        assert_eq!(store.card(card_id).unwrap().unwrap().reps, 1);
    }

    #[test]
    fn answer_cards_rejects_bad_ease() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let error = dispatch(
            &mut store,
            media(),
            "answerCards",
            &json!({"answers": [{"cardId": 1, "ease": 9}]}),
            &scheduler(),
            MathSyntax::Latex,
        )
        .unwrap_err();
        assert!(error.to_string().contains("ease"));
    }

    #[test]
    fn answer_card_helper_is_reused_by_the_http_api() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let decision = answer_card(
            &mut store,
            card_id,
            Rating::Good,
            store::now_secs().unwrap(),
            &scheduler(),
            0,
        )
        .unwrap();
        assert_eq!(decision.card.id, card_id);
    }

    #[test]
    fn answer_cards_validates_all_answers_before_applying_any() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let first = store.find_cards("").unwrap()[0];
        let mut second = note("Default");
        second["fields"]["Front"] = json!("Second question");
        call(&mut store, "addNote", json!({"note": second}));
        let second_id = store.find_cards("Second").unwrap()[0];

        let invalid = [
            json!({"answers": [
                {"cardId": first, "ease": 3},
                {"cardId": second_id, "ease": 9}
            ]}),
            json!({"answers": [
                {"cardId": first, "ease": 3},
                {"cardId": "x", "ease": 3}
            ]}),
        ];
        for params in invalid {
            let error = dispatch(
                &mut store,
                media(),
                "answerCards",
                &params,
                &scheduler(),
                MathSyntax::Latex,
            )
            .unwrap_err();
            assert!(error.to_string().contains("invalid parameter"), "{error}");
            assert_eq!(store.card(first).unwrap().unwrap().reps, 0);
            assert_eq!(store.card(second_id).unwrap().unwrap().reps, 0);
        }
    }

    #[test]
    fn valid_answer_followed_by_bad_ease_commits_nothing() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        let card_id = store.find_cards("").unwrap()[0];
        let error = dispatch(
            &mut store,
            media(),
            "answerCards",
            &json!({"answers": [
                {"cardId": card_id, "ease": 3},
                {"cardId": card_id, "ease": 9}
            ]}),
            &scheduler(),
            MathSyntax::Latex,
        )
        .unwrap_err();
        assert!(error.to_string().contains("ease"), "{error}");
        assert_eq!(store.card(card_id).unwrap().unwrap().reps, 0);
    }
}
