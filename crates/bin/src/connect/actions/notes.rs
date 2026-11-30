//! Note actions: adding notes and editing their fields.

use std::path::Path;

use ranki_model::AddNoteOptions;
use ranki_model::Deck;
use ranki_model::DuplicateScope;
use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::connect::actions::media::apply_media;
use crate::connect::actions::media::cleanup_stage;
use crate::connect::actions::media::finish_media;
use crate::connect::actions::media::media_cleanup_error;
use crate::connect::actions::media::prepare_media;
use crate::connect::actions::media::publish_media;
use crate::connect::actions::media::rollback_media;
use crate::connect::actions::media::stage_media;
use crate::connect::params::find_deck;
use crate::connect::params::find_model;
use crate::connect::params::member;
use crate::connect::rpc::RpcError;
use crate::connect::rpc::math_rpc_error;

struct NoteRequest<'a> {
    note: &'a Value,
    deck_name: &'a str,
    model_name: &'a str,
    fields: &'a Map<String, Value>,
}

fn parse_note_request(params: &Value) -> Result<NoteRequest<'_>, RpcError> {
    let note = member(params, "note")?;
    let deck_name = member(note, "deckName")?
        .as_str()
        .ok_or("invalid parameter: deckName")?;
    let model_name = member(note, "modelName")?
        .as_str()
        .ok_or("invalid parameter: modelName")?;
    let fields = member(note, "fields")?
        .as_object()
        .ok_or("invalid parameter: fields")?;
    Ok(NoteRequest {
        note,
        deck_name,
        model_name,
        fields,
    })
}

fn ordered_fields(
    fields: &Map<String, Value>,
    field_names: &[String],
) -> Vec<String> {
    field_names
        .iter()
        .map(|name| {
            fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .and_then(|(_, value)| value.as_str())
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "conversion syntax is threaded with the note request"
)]
pub fn add_note(
    store: &mut Collection,
    media_dir: &Path,
    params: &Value,
    math_syntax: MathSyntax,
) -> Result<Value, RpcError> {
    let NoteRequest {
        note,
        deck_name,
        model_name,
        fields,
    } = parse_note_request(params)?;

    let decks = store.deck_list()?;
    let models = store.models()?;
    let deck = find_deck(&decks, deck_name)
        .ok_or_else(|| format!("deck not found: {deck_name}"))?;
    let model = find_model(&models, model_name)
        .ok_or_else(|| format!("model not found: {model_name}"))?;

    for key in fields.keys() {
        if !model
            .fields
            .iter()
            .any(|name| name.eq_ignore_ascii_case(key))
        {
            return Err(format!("unknown field: {key}").into());
        }
    }
    let mut ordered = ordered_fields(fields, &model.fields);
    let options = note_options(note, &decks, deck.id)?;
    let media = prepare_media(note, &model.fields)?;
    apply_media(&media, &mut ordered);
    if ordered.first().is_none_or(|value| value.trim().is_empty()) {
        return Err("empty question".into());
    }
    let fields = ranki_math::to_storage(math_syntax, &ordered, &[])
        .map_err(|errors| math_rpc_error(&errors))?;
    let tags = note_tags(note)?;
    let (stage, staged) = stage_media(&media, media_dir)?;
    let published = match publish_media(&media, &staged, &stage, media_dir) {
        Ok(published) => published,
        Err(error) => {
            cleanup_stage(&stage);
            return Err(error);
        }
    };
    let ids = match store.add_note_with_options(
        &ranki_model::NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields,
            tags,
        },
        &options,
    ) {
        Ok(ids) => ids,
        Err(error) => {
            let rollback = rollback_media(&published)
                .err()
                .map(|detail| format!("; media rollback failed: {detail}"))
                .unwrap_or_default();
            return Err(format!("{error}{rollback}").into());
        }
    };
    let note_id = ids
        .first()
        .copied()
        .map(|card_id| store.card(card_id))
        .transpose()?
        .flatten()
        .map(|card| card.note_id);
    if let Err(error) = finish_media(&published) {
        return Err(media_cleanup_error(error, note_id));
    }
    Ok(note_id.map_or(Value::Null, |id| json!(id)))
}

#[expect(
    clippy::excessive_nesting,
    reason = "field lookup, validation, and conversion stay in one small handler"
)]
pub fn update_note_fields(
    store: &mut Collection,
    math_syntax: MathSyntax,
    params: &Value,
) -> Result<Value, RpcError> {
    let note = member(params, "note")?;
    let id = member(note, "id")?
        .as_i64()
        .ok_or("invalid parameter: id")?;
    let supplied = member(note, "fields")?
        .as_object()
        .ok_or("invalid parameter: fields")?;
    let mut stored = store
        .note(id)?
        .ok_or_else(|| format!("note not found: {id}"))?;
    let model = store
        .models()?
        .into_iter()
        .find(|model| model.id == stored.model_id)
        .ok_or_else(|| format!("model not found: {}", stored.model_id))?;
    for key in supplied.keys() {
        if !model
            .fields
            .iter()
            .any(|name| name.eq_ignore_ascii_case(key))
        {
            return Err(format!("unknown field: {key}").into());
        }
    }
    let loaded = ranki_math::to_editor(math_syntax, &stored.fields);
    let mut authored = loaded
        .iter()
        .map(|known| known.editor.clone())
        .collect::<Vec<_>>();
    for (index, name) in model.fields.iter().enumerate() {
        if let Some((_, value)) = supplied
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
        {
            let text = value.as_str().ok_or("invalid parameter: fields")?;
            let Some(slot) = authored.get_mut(index) else {
                continue;
            };
            slot.clear();
            slot.push_str(text);
        }
    }
    stored.fields = ranki_math::to_storage(math_syntax, &authored, &loaded)
        .map_err(|errors| math_rpc_error(&errors))?;
    store.update_note_checked(&stored, None, None)?;
    Ok(Value::Null)
}

fn bool_option(
    object: &Map<String, Value>,
    key: &str,
    invalid: &str,
) -> Result<Option<bool>, RpcError> {
    match object.get(key) {
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(invalid.into()),
        None => Ok(None),
    }
}

fn note_options(
    note: &Value,
    decks: &[Deck],
    deck_id: Id,
) -> Result<AddNoteOptions, RpcError> {
    let Some(options) = note.get("options") else {
        return Ok(AddNoteOptions::default());
    };
    let object = options.as_object().ok_or("invalid parameter: options")?;
    let allow_duplicate = bool_option(
        object,
        "allowDuplicate",
        "option parameter \"allowDuplicate\" must be boolean",
    )?
    .unwrap_or(false);
    let mut duplicate_scope = DuplicateScope::new_collection();
    if object
        .get("duplicateScope")
        .and_then(Value::as_str)
        .unwrap_or("collection")
        == "deck"
    {
        duplicate_scope.use_deck = true;
        duplicate_scope.deck_id = Some(deck_id);
    }
    if let Some(scoped) = object.get("duplicateScopeOptions") {
        let scoped_options = scoped
            .as_object()
            .ok_or("invalid parameter: duplicateScopeOptions")?;
        match scoped_options.get("deckName") {
            Some(Value::String(name)) if !name.trim().is_empty() => {
                let deck = find_deck(decks, name)
                    .ok_or_else(|| format!("deck not found: {name}"))?;
                duplicate_scope.deck_id = Some(deck.id);
            }
            Some(Value::String(_)) | None => {}
            Some(_) => {
                return Err(
                    "invalid parameter: duplicateScopeOptions.deckName".into(),
                );
            }
        }
        if let Some(value) = bool_option(
            scoped_options,
            "checkChildren",
            "option parameter \"duplicateScopeOptions.checkChildren\" must be boolean",
        )? {
            duplicate_scope.check_children = value;
        }
        if let Some(value) = bool_option(
            scoped_options,
            "checkAllModels",
            "option parameter \"duplicateScopeOptions.checkAllModels\" must be boolean",
        )? {
            duplicate_scope.check_all_models = value;
        }
    }
    Ok(AddNoteOptions {
        allow_duplicate,
        duplicate_scope,
    })
}

fn note_tags(note: &Value) -> Result<Vec<String>, RpcError> {
    match note.get("tags") {
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| RpcError::from("invalid parameter: tags"))
            })
            .collect(),
        Some(_) => Err("invalid parameter: tags".into()),
        None => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::MathSyntax;
    use ranki_model::Store;
    use ranki_storage::Collection;
    use serde_json::Value;
    use serde_json::json;

    use crate::connect::dispatch::dispatch;
    use crate::connect::dispatch::handle_body;
    use crate::connect::rpc::RpcResponse;
    use crate::connect::test_support::add_card;
    use crate::connect::test_support::call;
    use crate::connect::test_support::call_media;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::media;
    use crate::connect::test_support::note;
    use crate::connect::test_support::scheduler;

    #[test]
    fn add_note_returns_the_note_id() {
        let (_dir, mut store) = fixture();
        let id = add_card(&mut store);
        assert!(id > 0);
        let card_id = store.find_cards("").unwrap().first().copied().unwrap();
        let note_id = store.card(card_id).unwrap().unwrap().note_id;
        assert_eq!(id, note_id);
        assert_eq!(
            call(&mut store, "findCards", json!({"query": ""}))
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn add_note_rejects_unknown_fields() {
        let (_dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["fields"]["Missing"] = json!("x");
        let error = dispatch(
            &mut store,
            media(),
            "addNote",
            &json!({"note": payload}),
            &scheduler(),
            MathSyntax::Latex,
        )
        .unwrap_err();
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn add_note_rejects_duplicates_unless_explicitly_allowed() {
        let (dir, mut store) = fixture();
        add_card(&mut store);
        let mut payload = note("Default");
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(response.error.unwrap_or_default().contains("duplicate"));

        payload["options"] = json!({"allowDuplicate": true});
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None);
        assert!(response.result.as_i64().is_some_and(|id| id > 0));
    }

    #[test]
    fn add_note_supports_deck_duplicate_scope() {
        let (dir, mut store) = fixture();
        add_card(&mut store);
        let other = call(&mut store, "createDeck", json!({"deck": "Other"}))
            .as_i64()
            .unwrap();
        assert!(other > 0);

        let mut scoped = note("Other");
        scoped["options"] = json!({"duplicateScope": "deck"});
        let response = call_media(&dir, &mut store, json!({"note": scoped}));
        assert_eq!(response.error, None, "{response:?}");

        let global = note("Other");
        let response = call_media(&dir, &mut store, json!({"note": global}));
        assert!(response.error.unwrap_or_default().contains("duplicate"));

        let unknown = json!({
            "duplicateScope": "global",
        });
        let mut unknown_payload = note("Other");
        unknown_payload["options"] = unknown;
        let response =
            call_media(&dir, &mut store, json!({"note": unknown_payload}));
        assert!(response.error.unwrap_or_default().contains("duplicate"));
    }

    #[test]
    fn duplicate_scope_unknown_deck_name_is_rejected_before_staging() {
        let (dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["options"] =
            json!({"duplicateScopeOptions": {"deckName": "Missing"}});
        payload["picture"] = json!({
            "filename": "pic.png",
            "fields": ["Front"],
            "data": "cGl4ZWxz",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(
            response
                .error
                .unwrap_or_default()
                .contains("deck not found: Missing")
        );
        assert!(!dir.path().join("collection.media").exists());
        assert_eq!(store.find_cards("").unwrap(), Vec::<i64>::new());
    }

    #[test]
    fn duplicate_scope_options_read_nested_boolean_flags() {
        let note = json!({
            "options": {
                "checkChildren": "ignored",
                "checkAllModels": 3,
                "duplicateScopeOptions": {
                    "checkChildren": true,
                    "checkAllModels": true
                }
            }
        });

        let options = super::note_options(&note, &[], 1).unwrap();
        assert!(options.duplicate_scope.check_children);
        assert!(options.duplicate_scope.check_all_models);
    }

    #[test]
    fn duplicate_scope_resolves_an_empty_default_deck() {
        let (dir, mut store) = fixture();
        store.create_deck("Study").unwrap();
        let mut payload = note("Default");
        payload["options"] = json!({
            "duplicateScope": "deck",
            "duplicateScopeOptions": {"deckName": "Default"}
        });

        let first = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(first.result.is_i64(), "{first:?}");
        let second = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(
            second
                .error
                .as_deref()
                .is_some_and(|error| error.contains("duplicate")),
            "{second:?}"
        );
        payload["options"] = json!({
            "duplicateScope": "deck",
            "duplicateScopeOptions": {"deckName": " "}
        });
        let blank = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(
            blank
                .error
                .as_deref()
                .is_some_and(|error| error.contains("duplicate")),
            "{blank:?}"
        );
    }

    fn typst_call(
        store: &mut Collection,
        action: &str,
        params: &Value,
    ) -> RpcResponse {
        let body = serde_json::to_vec(&json!({
            "action": action, "version": 6, "params": params,
        }))
        .unwrap();
        handle_body(store, media(), &body, &scheduler(), MathSyntax::Typst)
    }

    #[test]
    fn typst_add_note_converts_math_and_reports_invalid_math() {
        let (_dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["fields"]["Front"] = json!("$x^2$");
        let response =
            typst_call(&mut store, "addNote", &json!({"note": payload}));
        assert_eq!(response.error, None);
        let card_id = store.find_cards("").unwrap()[0];
        let note_id = store.card(card_id).unwrap().unwrap().note_id;
        assert_eq!(
            store.note(note_id).unwrap().unwrap().fields,
            ["\\(x^2\\)", "Answer"]
        );

        let mut invalid = note("Default");
        invalid["fields"]["Front"] = json!("$x^2");
        let invalid_response =
            typst_call(&mut store, "addNote", &json!({"note": invalid}));
        assert_eq!(invalid_response.error_code, Some("invalid_data"));
        let message = invalid_response.error.unwrap_or_default();
        assert!(message.contains("field 1"), "{message}");
        assert_eq!(store.find_cards("").unwrap().len(), 1);
    }

    #[test]
    fn update_note_fields_converts_and_persists_math() {
        let (_dir, mut store) = fixture();
        let note_id = add_card(&mut store);
        let response = typst_call(
            &mut store,
            "updateNoteFields",
            &json!({"note": {"id": note_id, "fields": {"Front": "$y^2$"}}}),
        );
        assert_eq!(response.error, None);
        assert_eq!(response.result, json!(null));
        assert_eq!(
            store.note(note_id).unwrap().unwrap().fields,
            ["\\(y^2\\)", "Answer"]
        );

        let unknown = typst_call(
            &mut store,
            "updateNoteFields",
            &json!({"note": {"id": note_id, "fields": {"Missing": "x"}}}),
        );
        assert!(
            unknown
                .error
                .unwrap_or_default()
                .contains("unknown field: Missing")
        );
    }
}
