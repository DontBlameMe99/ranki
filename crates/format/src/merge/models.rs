//! Matching incoming note types to existing ones and merging their fields and templates.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

use ranki_model::NoteKind;
use ranki_model::NoteModel;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::FormatError;
use crate::ImportCounts;

use super::MergeState;
use super::SourceBlobs;
use super::claim_id;
use super::ords::existing_templates;
use super::ords::final_field_map;
use super::ords::final_template_map;
use super::ords::identity_templates;
use super::ords::merge_model_ords;
use super::ords::record_template_blobs;
use super::raw_stamps;
use super::should_update;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct SchemaKey {
    kind: i32,
    fields: Vec<String>,
    templates: Vec<(String, String)>,
    css: String,
    sort_field: u16,
}

#[derive(Clone, Debug)]
struct ModelIdentity {
    schema: Rc<SchemaKey>,
    original_id: Option<i64>,
    ascii_name: String,
    ascii_fields: Vec<String>,
    mtime: i64,
}

#[derive(Default)]
struct ModelIndex {
    ids: HashMap<i64, BTreeSet<usize>>,
    original_ids: HashMap<i64, BTreeSet<usize>>,
    schemas: HashMap<Rc<SchemaKey>, BTreeSet<usize>>,
    names: HashMap<String, BTreeSet<usize>>,
}

impl ModelIndex {
    fn build(models: &[NoteModel]) -> (Vec<ModelIdentity>, Self) {
        let identities: Vec<ModelIdentity> =
            models.iter().map(model_identity).collect();
        let mut index = Self::default();
        for (position, model) in models.iter().enumerate() {
            index.insert(position, model.id, &identities[position]);
        }
        (identities, index)
    }

    fn insert(
        &mut self,
        position: usize,
        model_id: i64,
        identity: &ModelIdentity,
    ) {
        let _ = self.ids.entry(model_id).or_default().insert(position);
        if let Some(original) = identity.original_id {
            let _ = self
                .original_ids
                .entry(original)
                .or_default()
                .insert(position);
        }
        let _ = self
            .schemas
            .entry(Rc::clone(&identity.schema))
            .or_default()
            .insert(position);
        let _ = self
            .names
            .entry(identity.ascii_name.clone())
            .or_default()
            .insert(position);
    }

    fn remove(
        &mut self,
        position: usize,
        model_id: i64,
        identity: &ModelIdentity,
    ) {
        remove_position(&mut self.ids, &model_id, position);
        if let Some(original) = identity.original_id {
            remove_position(&mut self.original_ids, &original, position);
        }
        remove_position(&mut self.schemas, &identity.schema, position);
        remove_position(&mut self.names, &identity.ascii_name, position);
    }

    fn first_id(&self, id: i64) -> Option<usize> {
        self.ids.get(&id)?.iter().next().copied()
    }

    fn first_original_with_schema(
        &self,
        original: i64,
        schema: &SchemaKey,
    ) -> Option<usize> {
        let by_original = self.original_ids.get(&original)?;
        let by_schema = self.schemas.get(schema)?;
        by_original.intersection(by_schema).next().copied()
    }

    fn first_id_with_schema(
        &self,
        id: i64,
        schema: &SchemaKey,
    ) -> Option<usize> {
        let by_id = self.ids.get(&id)?;
        let by_schema = self.schemas.get(schema)?;
        by_id.intersection(by_schema).next().copied()
    }

    fn first_same_name(
        &self,
        name: &str,
        schema: &SchemaKey,
        fields: &[String],
        identities: &[ModelIdentity],
    ) -> Option<usize> {
        self.names.get(name)?.iter().copied().find(|position| {
            let identity = &identities[*position];
            identity.schema.kind == schema.kind
                && identity.ascii_fields == fields
        })
    }

    fn first_original_or_id(&self, id: i64) -> Option<usize> {
        let by_original = self.original_ids.get(&id);
        let by_id = self.ids.get(&id);
        match (by_original, by_id) {
            (Some(original), Some(id)) => {
                original.iter().chain(id.iter()).min().copied()
            }
            (Some(positions), None) | (None, Some(positions)) => {
                positions.iter().next().copied()
            }
            (None, None) => None,
        }
    }
}

fn remove_position<K: Eq + Hash>(
    map: &mut HashMap<K, BTreeSet<usize>>,
    key: &K,
    position: usize,
) {
    let mut empty = false;
    if let Some(positions) = map.get_mut(key) {
        let _ = positions.remove(&position);
        empty = positions.is_empty();
    }
    if empty {
        let _ = map.remove(key);
    }
}

fn ascii_lower(text: &str) -> String {
    text.chars().map(|ch| ch.to_ascii_lowercase()).collect()
}

fn schema_key(model: &NoteModel) -> SchemaKey {
    SchemaKey {
        kind: model.kind.code(),
        fields: model
            .fields
            .iter()
            .map(|field| field.to_lowercase())
            .collect(),
        templates: model
            .templates
            .iter()
            .map(|template| {
                (
                    template.name.to_lowercase(),
                    template.question_format.clone(),
                )
            })
            .collect(),
        css: model.css.clone(),
        sort_field: model.sort_field_index,
    }
}

fn model_identity(model: &NoteModel) -> ModelIdentity {
    let (original_id, mtime) = raw_stamps(model.raw_json.as_deref());
    ModelIdentity {
        schema: Rc::new(schema_key(model)),
        original_id,
        ascii_name: ascii_lower(&model.name),
        ascii_fields: model
            .fields
            .iter()
            .map(|field| ascii_lower(field))
            .collect(),
        mtime,
    }
}

fn same_names_identity(left: &ModelIdentity, right: &ModelIdentity) -> bool {
    left.ascii_name == right.ascii_name
        && left.schema.kind == right.schema.kind
        && left.ascii_fields == right.ascii_fields
}

fn find_model_match(
    index: &ModelIndex,
    identities: &[ModelIdentity],
    source: &NoteModel,
    source_identity: &ModelIdentity,
    original: i64,
    merge_notetypes: bool,
) -> Option<usize> {
    let direct = index.first_id(source.id);
    let direct_match = direct.is_some_and(|position| {
        let target = &identities[position];
        same_names_identity(target, source_identity)
            || target.schema == source_identity.schema
    });
    if direct_match {
        direct
    } else if source.kind != NoteKind::Cloze {
        let sibling =
            index.first_original_with_schema(original, &source_identity.schema);
        let former_id =
            index.first_id_with_schema(original, &source_identity.schema);
        let same_name = index.first_same_name(
            &source_identity.ascii_name,
            &source_identity.schema,
            &source_identity.ascii_fields,
            identities,
        );
        sibling.or(former_id).or(same_name).or_else(|| {
            if merge_notetypes {
                direct.or_else(|| index.first_original_or_id(original))
            } else {
                None
            }
        })
    } else {
        None
    }
}

fn insert_new_model(
    destination: &mut Vec<NoteModel>,
    identities: &mut Vec<ModelIdentity>,
    index: &mut ModelIndex,
    source: &NoteModel,
    source_identity: &ModelIdentity,
    original: i64,
    used: &mut HashSet<i64>,
    effective_mtimes: &mut BTreeMap<i64, i64>,
    source_blobs: &SourceBlobs,
    state: &mut MergeState,
    conflicting: bool,
) -> Result<i64, FormatError> {
    let count = if conflicting {
        &mut state.report.notetype_outcomes.conflicting
    } else {
        &mut state.report.notetype_outcomes.new
    };
    ImportCounts::increment(count)?;

    let id = claim_id(state, used, source.id)?;
    let mut added = source.clone();
    added.id = id;
    set_original_id(&mut added, original);
    if state.unique_names {
        added.name = unique_model_name(index, &added.name);
    }
    let accepted = source_identity.mtime;
    let _ = effective_mtimes.insert(id, accepted);
    let _ = state.accepted_mtimes.insert(id, accepted);
    record_template_blobs(
        state,
        source.id,
        id,
        &identity_templates(source),
        source_blobs,
    );
    let _ = state.changed_models.insert(id);
    push_model(destination, identities, index, added);
    Ok(id)
}

fn merge_matching_model(
    destination: &mut Vec<NoteModel>,
    identities: &mut Vec<ModelIdentity>,
    index: &mut ModelIndex,
    source: &NoteModel,
    source_identity: &ModelIdentity,
    original: i64,
    position: usize,
    mapping: &mut BTreeMap<i64, i64>,
    used: &mut HashSet<i64>,
    effective_mtimes: &mut BTreeMap<i64, i64>,
    source_blobs: &SourceBlobs,
    state: &mut MergeState,
) -> Result<(), FormatError> {
    let target_id = destination[position].id;
    let _ = mapping.insert(source.id, target_id);
    let compatible = templates_match(&destination[position], source)
        && (identities[position].schema == source_identity.schema
            || same_names_identity(&identities[position], source_identity));
    let kind_conflict = destination[position].kind != source.kind;
    if kind_conflict || (!compatible && !state.options.merge_notetypes) {
        let id = insert_new_model(
            destination,
            identities,
            index,
            source,
            source_identity,
            original,
            used,
            effective_mtimes,
            source_blobs,
            state,
            false,
        )?;
        let _ = mapping.insert(source.id, id);
        return Ok(());
    }

    let accepted = source_identity.mtime;
    let will_update = should_update(
        state.options.update_notetypes,
        effective_mtimes
            .get(&target_id)
            .copied()
            .unwrap_or_default(),
        accepted,
    );
    let (template_map, committed) = if compatible {
        if will_update {
            let mut updated = source.clone();
            updated.id = target_id;
            updated.name.clone_from(&destination[position].name);
            set_original_id(&mut updated, original);
            (identity_templates(&updated), Some(updated))
        } else {
            if !destination[position].templates.is_empty() {
                let _ = state.restricted_templates.insert(source.id);
            }
            (existing_templates(&destination[position], source), None)
        }
    } else {
        let mut merged = destination[position].clone();
        let (_, templates) = merge_model_ords(&mut merged, source);
        if will_update {
            let mut updated = merged;
            updated.id = target_id;
            updated.name.clone_from(&destination[position].name);
            set_original_id(&mut updated, original);
            (templates, Some(updated))
        } else {
            if !destination[position].templates.is_empty() {
                let _ = state.restricted_templates.insert(source.id);
            }
            (existing_templates(&destination[position], source), None)
        }
    };
    let _ = state.template_maps.insert(source.id, template_map.clone());
    if let Some(mut updated) = committed {
        set_model_mtime(&mut updated, accepted);
        replace_model(destination, identities, index, position, updated);
        let _ = state.changed_models.insert(target_id);
        let _ = effective_mtimes.insert(target_id, accepted);
        let _ = state.accepted_mtimes.insert(target_id, accepted);
        record_template_blobs(
            state,
            source.id,
            target_id,
            &template_map,
            source_blobs,
        );
        let _ = ImportCounts::increment(
            &mut state.report.notetype_outcomes.updated,
        );
    } else {
        let _ = ImportCounts::increment(
            &mut state.report.notetype_outcomes.duplicate,
        );
    }
    Ok(())
}

fn finalize_model_maps(
    destination: &[NoteModel],
    incoming: &[NoteModel],
    mapping: &BTreeMap<i64, i64>,
    index: &ModelIndex,
    state: &mut MergeState,
) {
    let sources: BTreeMap<i64, &NoteModel> =
        incoming.iter().map(|model| (model.id, model)).collect();
    for (source_id, target_id) in mapping {
        let Some(source) = sources.get(source_id) else {
            continue;
        };
        let Some(position) = index.first_id(*target_id) else {
            continue;
        };
        let target = &destination[position];
        let _ = state
            .field_maps
            .insert(*source_id, final_field_map(target, source));
        let _ = state
            .sort_fields
            .insert(*source_id, usize::from(target.sort_field_index));
        let _ = state
            .source_sort_fields
            .insert(*source_id, usize::from(source.sort_field_index));
        let _ = state
            .template_maps
            .insert(*source_id, final_template_map(target, source));
    }
}

pub(super) fn merge_models(
    destination: &mut Vec<NoteModel>,
    incoming: &[NoteModel],
    target_mtimes: &BTreeMap<i64, i64>,
    deck_map: &BTreeMap<i64, i64>,
    source_blobs: &SourceBlobs,
    state: &mut MergeState,
) -> Result<BTreeMap<i64, i64>, FormatError> {
    let mut mapping = BTreeMap::new();
    let mut used: HashSet<i64> =
        destination.iter().map(|model| model.id).collect();
    let mut effective_mtimes = target_mtimes.clone();
    let (mut identities, mut index) = ModelIndex::build(destination);

    for incoming_model in incoming {
        let mut source = incoming_model.clone();
        if !deck_map.is_empty() {
            remap_model_decks(&mut source, deck_map);
        }
        let source_identity = model_identity(&source);
        let original = source_identity.original_id.unwrap_or(source.id);
        let position = find_model_match(
            &index,
            &identities,
            &source,
            &source_identity,
            original,
            state.options.merge_notetypes,
        );
        if source.kind == NoteKind::Cloze {
            let _ = state.cloze_models.insert(source.id);
        }
        if let Some(position) = position {
            merge_matching_model(
                destination,
                &mut identities,
                &mut index,
                &source,
                &source_identity,
                original,
                position,
                &mut mapping,
                &mut used,
                &mut effective_mtimes,
                source_blobs,
                state,
            )?;
        } else {
            let conflicting = source.kind == NoteKind::Cloze
                && destination.iter().any(|model| {
                    model.kind == NoteKind::Normal
                        && model.name.eq_ignore_ascii_case(&source.name)
                })
                || source.kind == NoteKind::Normal
                    && destination.iter().any(|model| {
                        model.kind == NoteKind::Cloze
                            && model.name.eq_ignore_ascii_case(&source.name)
                    });
            let id = insert_new_model(
                destination,
                &mut identities,
                &mut index,
                &source,
                &source_identity,
                original,
                &mut used,
                &mut effective_mtimes,
                source_blobs,
                state,
                conflicting,
            )?;
            let _ = mapping.insert(source.id, id);
        }
    }
    finalize_model_maps(destination, incoming, &mapping, &index, state);
    Ok(mapping)
}

fn push_model(
    destination: &mut Vec<NoteModel>,
    identities: &mut Vec<ModelIdentity>,
    index: &mut ModelIndex,
    model: NoteModel,
) {
    let position = destination.len();
    let identity = model_identity(&model);
    index.insert(position, model.id, &identity);
    identities.push(identity);
    destination.push(model);
}

fn replace_model(
    destination: &mut [NoteModel],
    identities: &mut [ModelIdentity],
    index: &mut ModelIndex,
    position: usize,
    model: NoteModel,
) {
    let old_id = destination[position].id;
    let old_identity = identities[position].clone();
    let new_identity = model_identity(&model);
    index.remove(position, old_id, &old_identity);
    destination[position] = model;
    let new_id = destination[position].id;
    identities[position] = new_identity.clone();
    index.insert(position, new_id, &new_identity);
}

fn remap_model_decks(model: &mut NoteModel, deck_map: &BTreeMap<i64, i64>) {
    let Some(raw) = model.raw_json.as_deref() else {
        return;
    };
    let Ok(mut entry) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let Some(object) = entry.as_object_mut() else {
        return;
    };
    remap_number(object, "did", deck_map);
    if let Some(templates) =
        object.get_mut("tmpls").and_then(Value::as_array_mut)
    {
        for template in templates.iter_mut() {
            if let Some(template) = template.as_object_mut() {
                remap_number(template, "did", deck_map);
            }
        }
    }
    model.raw_json = serde_json::to_string(&entry).ok();
}

fn unique_model_name(index: &ModelIndex, name: &str) -> String {
    let key = ascii_lower(name);
    if !index.names.contains_key(&key) {
        return name.to_owned();
    }
    for suffix in 2_u32..u32::MAX {
        let candidate = format!("{name} {suffix}");
        if !index.names.contains_key(&ascii_lower(&candidate)) {
            return candidate;
        }
    }
    name.to_owned()
}

fn set_original_id(model: &mut NoteModel, id: i64) {
    let mut entry = model
        .raw_json
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or_else(|| Value::Object(Map::new()));
    if let Some(object) = entry.as_object_mut() {
        let _ = object.insert("originalId".to_owned(), json!(id));
        model.raw_json = serde_json::to_string(&entry).ok();
    }
}

fn templates_match(target: &NoteModel, source: &NoteModel) -> bool {
    target.templates.len() == source.templates.len()
        && target.templates.iter().zip(source.templates.iter()).all(
            |(target, source)| {
                target.name.eq_ignore_ascii_case(&source.name)
                    && target.ord == source.ord
            },
        )
}

fn set_model_mtime(model: &mut NoteModel, mtime: i64) {
    let Some(raw) = model.raw_json.as_deref() else {
        return;
    };
    let Ok(mut entry) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    if let Some(object) = entry.as_object_mut() {
        let _ = object.insert("mod".to_owned(), json!(mtime));
        model.raw_json = serde_json::to_string(&entry).ok();
    }
}

fn remap_number(
    object: &mut Map<String, Value>,
    field: &str,
    mapping: &BTreeMap<i64, i64>,
) {
    if let Some(old_id) = object.get(field).and_then(Value::as_i64)
        && let Some(new_id) = mapping.get(&old_id)
    {
        let _ = object.insert(field.to_owned(), Value::from(*new_id));
    }
}
