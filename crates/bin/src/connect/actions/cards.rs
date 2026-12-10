//! Card actions: searching, describing, and answering cards.

use ranki_core::FsrsScheduler;
use ranki_model::Deck;
use ranki_model::Id;
use ranki_model::Note;
use ranki_model::NoteModel;
use ranki_model::Rating;
use ranki_model::Store;
use ranki_model::cloze::ClozeMarker;
use ranki_model::cloze_markers;
use ranki_model::template::FieldValues;
use ranki_model::template::render_template;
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
use crate::store::now_secs;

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

/// Renders one card side through the shared template path, with the cloze
/// deletion for this card masked on the question and opened on the answer.
fn rendered_sides(
    model: &NoteModel,
    note: &Note,
    ordinal: u16,
) -> (String, String) {
    let Some(template) = model.template_for(ordinal) else {
        return (
            note.fields.first().cloned().unwrap_or_default(),
            note.fields.join(" / "),
        );
    };
    let fields = FieldValues::new(&model.fields, &note.fields);
    let source = |format: &str| {
        if model.is_image_occlusion() {
            format.replace("{{cloze:Occlusion}}", "")
        } else {
            format.to_owned()
        }
    };
    let question =
        render_template(&source(&template.question_format), fields, "").0;
    let answer =
        render_template(&source(&template.answer_format), fields, &question).0;
    if model.is_cloze() {
        (
            cloze_side(&question, ordinal, false),
            cloze_side(&answer, ordinal, true),
        )
    } else {
        (question, answer)
    }
}

fn cloze_side(text: &str, ordinal: u16, answer: bool) -> String {
    let markers = cloze_markers(text);
    render_cloze_range(text, &markers, 0, text.len(), ordinal, answer)
}

#[expect(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    reason = "the range walk shares text, markers, and bounds"
)]
fn render_cloze_range(
    text: &str,
    markers: &[ClozeMarker<'_>],
    start: usize,
    end: usize,
    ordinal: u16,
    answer: bool,
) -> String {
    let target = u32::from(ordinal).saturating_add(1);
    let mut output = String::with_capacity(end.saturating_sub(start));
    let mut cursor = start;
    for marker in markers {
        if marker.start < start || marker.start >= end || marker.start < cursor
        {
            continue;
        }
        output.push_str(text.get(cursor..marker.start).unwrap_or_default());
        // The body is `answer::hint`. The hint shows on the question in
        // place of the answer it hints at, like the review UI draws it.
        let (body, hint) = split_cloze_body(marker.body);
        if !answer && marker.numbers.contains(&target) {
            if hint.is_empty() {
                output.push_str("[…]");
            } else {
                output.push('[');
                output.push_str(hint);
                output.push(']');
            }
        } else {
            let body_start = (marker.body.as_ptr() as usize)
                .wrapping_sub(text.as_ptr() as usize);
            output.push_str(&render_cloze_range(
                text,
                markers,
                body_start,
                body_start.saturating_add(body.len()),
                ordinal,
                answer,
            ));
        }
        cursor = marker.end;
    }
    output.push_str(text.get(cursor..end).unwrap_or_default());
    output
}

/// Splits a cloze body into answer and hint at the first `::` outside any
/// nested marker, because a nested marker carries its own separator.
fn split_cloze_body(body: &str) -> (&str, &str) {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let pair = bytes.get(index..index.saturating_add(2));
        if pair == Some(&b"{{"[..]) {
            depth = depth.saturating_add(1);
            index = index.saturating_add(2);
            continue;
        }
        if pair == Some(&b"}}"[..]) {
            depth = depth.saturating_sub(1);
            index = index.saturating_add(2);
            continue;
        }
        if depth == 0 && pair == Some(&b"::"[..]) {
            return (
                body.get(..index).unwrap_or_default(),
                body.get(index.saturating_add(2)..).unwrap_or_default(),
            );
        }
        index = index.saturating_add(1);
    }
    (body, "")
}

pub fn bury_cards(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "cards")?;
    for id in &ids {
        if store.card(*id)?.is_none() {
            return Err(format!("card not found: {id}").into());
        }
    }
    store.bury_cards(&ids)?;
    Ok(Value::Null)
}

pub fn get_num_cards_reviewed_today(
    store: &Collection,
) -> Result<Value, RpcError> {
    let now = now_secs()?;
    let timing = store.timing(now)?;
    let day_start = timing.next_day_at.saturating_sub(86_400);
    let count = store.review_count_since(day_start.saturating_mul(1_000))?;
    Ok(json!(count))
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
    let (question, answer) =
        if let (Some(found_model), Some(found_note)) = (model, note.as_ref()) {
            rendered_sides(found_model, found_note, card.ordinal)
        } else {
            let question = note
                .as_ref()
                .and_then(|entry| entry.fields.first())
                .cloned()
                .unwrap_or_default();
            let answer = note
                .as_ref()
                .map_or(String::new(), |entry| entry.fields.join(" / "));
            (question, answer)
        };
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
        "flags": card.flags,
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
    use ranki_model::Store;
    use serde_json::json;

    use crate::connect::dispatch::dispatch;
    use crate::connect::test_support::add_card;
    use crate::connect::test_support::call;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::media;
    use crate::connect::test_support::note;
    use crate::connect::test_support::scheduler;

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
    fn cloze_side_shows_the_hint_and_opens_nested_markers() {
        use super::cloze_side;

        let text = "The {{c1::capital::France}} is {{c2::big}}.";
        assert_eq!(cloze_side(text, 0, false), "The [France] is big.");
        assert_eq!(cloze_side(text, 0, true), "The capital is big.");
        assert_eq!(
            cloze_side("{{c1::outer {{c2::inner}} end}}", 1, true),
            "outer inner end"
        );
    }

    #[test]
    fn find_cards_rejects_unknown_operands() {
        let (_dir, mut store) = fixture();
        add_card(&mut store);
        for query in ["bogus:1", "rated:1:9"] {
            let params = json!({"query": query});
            let error = dispatch(
                &mut store,
                media(),
                "findCards",
                &params,
                &scheduler(),
                MathSyntax::Latex,
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("unsupported search operand")
                    || error.to_string().contains("invalid rated:"),
                "{query}: {error}"
            );
        }
        let params = json!({"query": "Front:*"});
        assert!(
            dispatch(
                &mut store,
                media(),
                "findCards",
                &params,
                &scheduler(),
                MathSyntax::Latex,
            )
            .is_ok()
        );
    }
}
