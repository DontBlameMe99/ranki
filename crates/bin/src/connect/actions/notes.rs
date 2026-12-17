use ranki_model::AddNoteOptions;
use ranki_model::Deck;
use ranki_model::DuplicateScope;
use ranki_model::Id;
use ranki_model::Store;
use ranki_model::TagEdit;
use ranki_storage::NoteUpdate;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::connect::actions::media::apply_media;
use crate::connect::actions::media::media_cleanup_error;
use crate::connect::actions::media::prepare_media;
use crate::connect::actions::media::publish_media;
use crate::connect::actions::media::stage_media;
use crate::connect::dispatch::ActionContext;
use crate::connect::params::member;
use crate::connect::params::param_ids;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;
use crate::connect::rpc::math_rpc_error;
use crate::store::find_deck_named;
use crate::store::find_model_by_id;
use crate::store::find_model_named;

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

fn validate_known_fields(
    fields: &Map<String, Value>,
    field_names: &[String],
) -> Result<(), RpcError> {
    for key in fields.keys() {
        if !field_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(key))
        {
            return Err(format!("unknown field: {key}").into());
        }
    }
    Ok(())
}

pub fn add_note(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let note = member(params, "note")?;
    let deck_name = member(note, "deckName")?
        .as_str()
        .ok_or("invalid parameter: deckName")?;
    let model_name = member(note, "modelName")?
        .as_str()
        .ok_or("invalid parameter: modelName")?;
    let note_fields = member(note, "fields")?
        .as_object()
        .ok_or("invalid parameter: fields")?;
    let decks = ctx.store.deck_list()?;
    let models = ctx.store.models()?;
    let deck = find_deck_named(&decks, deck_name)
        .ok_or_else(|| format!("deck not found: {deck_name}"))?;
    let model = find_model_named(&models, model_name)
        .ok_or_else(|| format!("model not found: {model_name}"))?;
    validate_known_fields(note_fields, &model.fields)?;
    let mut ordered = ordered_fields(note_fields, &model.fields);
    let options = note_options(note, &decks, deck.id)?;
    let media = prepare_media(note, &model.fields)?;
    apply_media(&media, &mut ordered);
    if ordered.first().is_none_or(|value| value.trim().is_empty()) {
        return Err("empty question".into());
    }
    let fields = ranki_math::to_storage(ctx.math_syntax, &ordered, &[])
        .map_err(|errors| math_rpc_error(&errors))?;
    let tags = note_tags(note)?;
    let staged = stage_media(&media, ctx.media_dir)?;
    let published = match publish_media(&media, &staged, ctx.media_dir) {
        Ok(published) => published,
        Err(error) => {
            staged.cleanup();
            return Err(error);
        }
    };
    let ids = match ctx.store.add_note_with_options(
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
            let rollback =
                published.rollback().err().map_or_default(|detail| {
                    format!("; media rollback failed: {detail}")
                });
            return Err(format!("{error}{rollback}").into());
        }
    };
    let note_id = ids
        .first()
        .copied()
        .map(|card_id| ctx.store.card(card_id))
        .transpose()?
        .flatten()
        .map(|card| card.note_id);
    if let Err(error) = published.finish() {
        return Err(media_cleanup_error(error, note_id));
    }
    Ok(note_id.map_or(Value::Null, |id| json!(id)))
}

fn apply_supplied_fields(
    authored: &mut [String],
    supplied: &Map<String, Value>,
    field_names: &[String],
) -> Result<(), RpcError> {
    for (index, name) in field_names.iter().enumerate() {
        let Some((_, value)) = supplied
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let text = value.as_str().ok_or("invalid parameter: fields")?;
        let Some(slot) = authored.get_mut(index) else {
            continue;
        };
        slot.clear();
        slot.push_str(text);
    }
    Ok(())
}

pub fn update_note_fields(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let note = member(params, "note")?;
    let id = member(note, "id")?
        .as_i64()
        .ok_or("invalid parameter: id")?;
    let supplied = member(note, "fields")?
        .as_object()
        .ok_or("invalid parameter: fields")?;
    let mut stored = ctx
        .store
        .note(id)?
        .ok_or_else(|| format!("note not found: {id}"))?;
    let models = ctx.store.models()?;
    let model = find_model_by_id(&models, stored.model_id)
        .ok_or_else(|| format!("model not found: {}", stored.model_id))?;
    validate_known_fields(supplied, &model.fields)?;
    let loaded = ranki_math::to_editor(ctx.math_syntax, &stored.fields);
    let mut authored = loaded
        .iter()
        .map(|known| known.editor.clone())
        .collect::<Vec<_>>();
    apply_supplied_fields(&mut authored, supplied, &model.fields)?;
    stored.fields = ranki_math::to_storage(ctx.math_syntax, &authored, &loaded)
        .map_err(|errors| math_rpc_error(&errors))?;
    ctx.store
        .update_note_checked(NoteUpdate::in_place(&stored))?;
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
    let duplicate_scope = parse_duplicate_scope(object, decks, deck_id)?;
    Ok(AddNoteOptions {
        allow_duplicate,
        duplicate_scope,
    })
}

fn parse_duplicate_scope(
    object: &Map<String, Value>,
    decks: &[Deck],
    deck_id: Id,
) -> Result<DuplicateScope, RpcError> {
    let use_deck = object
        .get("duplicateScope")
        .and_then(Value::as_str)
        .unwrap_or("collection")
        == "deck";
    let Some(scoped) = object.get("duplicateScopeOptions") else {
        return Ok(if use_deck {
            DuplicateScope::deck(Some(deck_id))
        } else {
            DuplicateScope::new_collection()
        });
    };
    let options = scoped
        .as_object()
        .ok_or("invalid parameter: duplicateScopeOptions")?;
    let deck_override = scoped_deck_override(options, decks)?;
    let children = bool_option(
        options,
        "checkChildren",
        "option parameter \"duplicateScopeOptions.checkChildren\" must be boolean",
    )?
    .unwrap_or(false);
    let models = bool_option(
        options,
        "checkAllModels",
        "option parameter \"duplicateScopeOptions.checkAllModels\" must be boolean",
    )?
    .unwrap_or(false);
    if use_deck {
        Ok(DuplicateScope::deck(Some(deck_override.unwrap_or(deck_id)))
            .checking_children(children)
            .checking_all_models(models))
    } else {
        Ok(DuplicateScope { deck: None, models })
    }
}

fn scoped_deck_override(
    options: &Map<String, Value>,
    decks: &[Deck],
) -> Result<Option<Id>, RpcError> {
    match options.get("deckName") {
        Some(Value::String(name)) if !name.trim().is_empty() => {
            let deck = find_deck_named(decks, name)
                .ok_or_else(|| format!("deck not found: {name}"))?;
            Ok(Some(deck.id))
        }
        Some(Value::String(_)) | None => Ok(None),
        Some(_) => {
            Err("invalid parameter: duplicateScopeOptions.deckName".into())
        }
    }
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
    ctx: &ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let query = param_str(params, "query")?;
    let card_ids = ctx.store.find_cards(query)?;
    let mut note_ids = Vec::new();
    for card_id in card_ids {
        if let Some(card) = ctx.store.card(card_id)?
            && !note_ids.contains(&card.note_id)
        {
            note_ids.push(card.note_id);
        }
    }
    Ok(json!(note_ids))
}

pub fn notes_info(
    ctx: &ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let models = ctx.store.models()?;
    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(note) = ctx.store.note(id)? else {
            result.push(Value::Null);
            continue;
        };
        let model = models.iter().find(|model| model.id == note.model_id);
        let fields = super::cards::field_values(model, Some(&note));
        result.push(json!({
            "noteId": note.id,
            "id": note.id,
            "guid": note.guid,
            "modelName": model.map_or(String::new(), |entry| entry.name.clone()),
            "tags": note.tags,
            "fields": fields,
            "sortField": note.sort_field,
            "cards": ctx.store.card_ids_for_note(id)?,
            "mod": note.modified,
        }));
    }
    Ok(json!(result))
}

pub fn delete_notes(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    for id in &ids {
        if ctx.store.note(*id)?.is_none() {
            return Err(format!("note not found: {id}").into());
        }
    }
    for id in ids {
        ctx.store.remove_note(id)?;
    }
    Ok(Value::Null)
}

fn tag_list_param(params: &Value) -> Result<Vec<String>, RpcError> {
    let tags = param_str(params, "tags")?;
    Ok(tags.split_whitespace().map(str::to_owned).collect())
}

fn require_notes(
    ctx: &ActionContext<'_>,
    ids: &[Id],
) -> Result<Vec<ranki_model::Note>, RpcError> {
    let mut notes = Vec::with_capacity(ids.len());
    for id in ids {
        match ctx.store.note(*id)? {
            Some(note) => notes.push(note),
            None => return Err(format!("note not found: {id}").into()),
        }
    }
    Ok(notes)
}

pub fn add_tags(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let tags = tag_list_param(params)?;
    require_notes(ctx, &ids)?;
    ctx.store.edit_note_tags(&ids, &TagEdit::adding(&tags))?;
    Ok(Value::Null)
}

pub fn remove_tags(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let tags = tag_list_param(params)?;
    require_notes(ctx, &ids)?;
    ctx.store.edit_note_tags(&ids, &TagEdit::removing(&tags))?;
    Ok(Value::Null)
}

pub fn update_note_tags(
    ctx: &mut ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let ids = param_ids(params, "notes")?;
    let tags = tag_list_param(params)?;
    let notes = require_notes(ctx, &ids)?;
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
        ctx.store
            .edit_note_tags(&[note.id], &TagEdit::between(&add, &remove))?;
    }
    Ok(Value::Null)
}

pub fn can_add_notes(
    ctx: &ActionContext<'_>,
    params: &Value,
) -> Result<Value, RpcError> {
    let notes = member(params, "notes")?
        .as_array()
        .ok_or("invalid parameter: notes")?;
    let decks = ctx.store.deck_list()?;
    let models = ctx.store.models()?;
    let can_add = |note: &Value| -> Result<bool, RpcError> {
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
            find_deck_named(&decks, deck_name),
            find_model_named(&models, model_name),
        ) else {
            return Ok(false);
        };
        if validate_known_fields(fields, &model.fields).is_err() {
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
        let options = note_options(note, &decks, deck.id)?;
        let Ok(converted) =
            ranki_math::to_storage(ctx.math_syntax, &ordered, &[])
        else {
            return Ok(false);
        };
        let tags = note_tags(note)?;
        Ok(ctx.store.can_add_note(
            &ranki_model::NewNote {
                model_id: model.id,
                deck_id: deck.id,
                fields: converted,
                tags,
            },
            &options,
        )?)
    };
    let mut result = Vec::with_capacity(notes.len());
    for note in notes {
        result.push(can_add(note)?);
    }
    Ok(json!(result))
}
