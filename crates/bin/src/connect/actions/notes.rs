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
use crate::connect::params::member;
use crate::connect::params::param_ids;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::connect::rpc::math_rpc_error;
use crate::store::find_deck_named;
use crate::store::find_model_by_id;
use crate::store::find_model_named;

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
    let deck = find_deck_named(&decks, deck_name)
        .ok_or_else(|| format!("deck not found: {deck_name}"))?;
    let model = find_model_named(&models, model_name)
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
    let models = store.models()?;
    let model = find_model_by_id(&models, stored.model_id)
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
                let deck = find_deck_named(decks, name)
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

pub fn find_notes(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let query = param_str(params, "query")?;
    let card_ids = store.find_cards(query)?;
    let mut note_ids = Vec::new();
    for card_id in card_ids {
        if let Some(card) = store.card(card_id)?
            && !note_ids.contains(&card.note_id)
        {
            note_ids.push(card.note_id);
        }
    }
    Ok(json!(note_ids))
}

pub fn notes_info(
    store: &Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let models = store.models()?;
    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(note) = store.note(id)? else {
            result.push(Value::Null);
            continue;
        };
        let model = models.iter().find(|model| model.id == note.model_id);
        let fields = note_field_values(model, &note);
        result.push(json!({
            "noteId": note.id,
            "id": note.id,
            "guid": note.guid,
            "modelName": model.map_or(String::new(), |entry| entry.name.clone()),
            "tags": note.tags,
            "fields": fields,
            "sortField": note.sort_field,
            "cards": store.card_ids_for_note(id)?,
            "mod": note.modified,
        }));
    }
    Ok(json!(result))
}

fn note_field_values(
    found_model: Option<&ranki_model::NoteModel>,
    note: &ranki_model::Note,
) -> Map<String, Value> {
    let mut fields = Map::new();
    let Some(model) = found_model else {
        return fields;
    };
    for (ord, (name, value)) in
        model.fields.iter().zip(note.fields.iter()).enumerate()
    {
        let order = i64::try_from(ord).unwrap_or_default();
        fields.insert(name.clone(), json!({"value": value, "order": order}));
    }
    fields
}

pub fn delete_notes(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    for id in &ids {
        if store.note(*id)?.is_none() {
            return Err(format!("note not found: {id}").into());
        }
    }
    for id in ids {
        store.remove_note(id)?;
    }
    Ok(Value::Null)
}

fn tag_list_param(params: &Value) -> Result<Vec<String>, RpcError> {
    let tags = param_str(params, "tags")?;
    Ok(tags.split_whitespace().map(str::to_owned).collect())
}

fn require_notes(
    store: &Collection,
    ids: &[Id],
) -> Result<Vec<ranki_model::Note>, RpcError> {
    let mut notes = Vec::with_capacity(ids.len());
    for id in ids {
        match store.note(*id)? {
            Some(note) => notes.push(note),
            None => return Err(format!("note not found: {id}").into()),
        }
    }
    Ok(notes)
}

pub fn add_tags(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let tags = tag_list_param(params)?;
    require_notes(store, &ids)?;
    store.edit_note_tags(&ids, &tags, &[])?;
    Ok(Value::Null)
}

pub fn remove_tags(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let tags = tag_list_param(params)?;
    require_notes(store, &ids)?;
    store.edit_note_tags(&ids, &[], &tags)?;
    Ok(Value::Null)
}

pub fn update_note_tags(
    store: &mut Collection,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let tags = tag_list_param(params)?;
    let notes = require_notes(store, &ids)?;
    for note in &notes {
        let add = tags
            .iter()
            .filter(|tag| {
                !note
                    .tags
                    .iter()
                    .any(|current| current.eq_ignore_ascii_case(tag))
            })
            .cloned()
            .collect::<Vec<_>>();
        let remove = note
            .tags
            .iter()
            .filter(|current| {
                !tags.iter().any(|tag| tag.eq_ignore_ascii_case(current))
            })
            .cloned()
            .collect::<Vec<_>>();
        store.edit_note_tags(&[note.id], &add, &remove)?;
    }
    Ok(Value::Null)
}

pub fn can_add_notes(
    store: &Collection,
    params: &Value,
    math_syntax: MathSyntax,
) -> Result<Value, RpcError> {
    let notes = member(params, "notes")?
        .as_array()
        .ok_or("invalid parameter: notes")?;
    let decks = store.deck_list()?;
    let models = store.models()?;
    let mut result = Vec::with_capacity(notes.len());
    for note in notes {
        result.push(can_add_one(store, note, &decks, &models, math_syntax)?);
    }
    Ok(json!(result))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the check shares the note request inputs with add_note"
)]
fn can_add_one(
    store: &Collection,
    note: &Value,
    decks: &[Deck],
    models: &[ranki_model::NoteModel],
    math_syntax: MathSyntax,
) -> Result<bool, RpcError> {
    let deck_name = member(note, "deckName")?
        .as_str()
        .ok_or("invalid parameter: deckName")?;
    let model_name = member(note, "modelName")?
        .as_str()
        .ok_or("invalid parameter: modelName")?;
    let fields = member(note, "fields")?
        .as_object()
        .ok_or("invalid parameter: fields")?;
    let (Some(deck), Some(model)) = (
        find_deck_named(decks, deck_name),
        find_model_named(models, model_name),
    ) else {
        return Ok(false);
    };
    if fields.keys().any(|key| {
        !model
            .fields
            .iter()
            .any(|name| name.eq_ignore_ascii_case(key))
    }) {
        return Ok(false);
    }
    let mut ordered = ordered_fields(fields, &model.fields);
    let Ok(media) = prepare_media(note, &model.fields) else {
        return Ok(false);
    };
    apply_media(&media, &mut ordered);
    if ordered.first().is_none_or(|value| value.trim().is_empty()) {
        return Ok(false);
    }
    let options = note_options(note, decks, deck.id)?;
    let Ok(converted) = ranki_math::to_storage(math_syntax, &ordered, &[])
    else {
        return Ok(false);
    };
    let tags = note_tags(note)?;
    Ok(store.can_add_note(
        &ranki_model::NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: converted,
            tags,
        },
        &options,
    )?)
}
