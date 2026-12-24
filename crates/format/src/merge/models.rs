use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::Hash;
use std::mem;
use std::rc::Rc;

use ranki_model::NoteKind;
use ranki_model::NoteModel;
use ranki_model::StockModelKind;
use ranki_model::stock::STOCK_LATEX_POST;
use ranki_model::stock::STOCK_LATEX_PRE;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::FormatError;

use super::MergeState;
use super::Metadata;
use super::NotetypeCount;
use super::TemplateBlobMap;
use super::claim_id;
use super::ords::TemplateBlobTarget;
use super::ords::existing_templates;
use super::ords::final_field_map;
use super::ords::identity_templates;
use super::ords::merge_model_ords;
use super::ords::record_template_blobs;
use super::raw_stamps;
use super::should_update;
use crate::UpdateCondition;

impl MergeState {
    fn remap_model_decks(&self, model: &mut NoteModel) {
        if !self.deck_map.is_empty() {
            remap_model_decks(model, &self.deck_map);
        }
    }

    fn record_template_overrides(
        &mut self,
        blobs: &TemplateBlobMap,
        target: &TemplateBlobTarget<'_>,
    ) {
        record_template_blobs(&mut self.template_blob_overrides, blobs, target);
    }
}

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
    stock_kind: Option<StockModelKind>,
    mtime: i64,
}

#[derive(Clone, Copy)]
struct ModelSlot<'a> {
    position: usize,
    id: i64,
    identity: &'a ModelIdentity,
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
        for (position, (model, identity)) in
            models.iter().zip(&identities).enumerate()
        {
            index.insert(&ModelSlot {
                position,
                id: model.id,
                identity,
            });
        }
        (identities, index)
    }

    fn insert(&mut self, slot: &ModelSlot<'_>) {
        let _ = self.ids.entry(slot.id).or_default().insert(slot.position);
        if let Some(original) = slot.identity.original_id {
            let _ = self
                .original_ids
                .entry(original)
                .or_default()
                .insert(slot.position);
        }
        let _ = self
            .schemas
            .entry(Rc::clone(&slot.identity.schema))
            .or_default()
            .insert(slot.position);
        let _ = self
            .names
            .entry(slot.identity.ascii_name.clone())
            .or_default()
            .insert(slot.position);
    }

    fn remove(&mut self, slot: &ModelSlot<'_>) {
        remove_position(&mut self.ids, &slot.id, slot.position);
        if let Some(original) = slot.identity.original_id {
            remove_position(&mut self.original_ids, &original, slot.position);
        }
        remove_position(
            &mut self.schemas,
            &slot.identity.schema,
            slot.position,
        );
        remove_position(
            &mut self.names,
            &slot.identity.ascii_name,
            slot.position,
        );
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

    fn first_named_position(
        &self,
        name: &str,
        matches: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        self.names
            .get(name)?
            .iter()
            .copied()
            .find(|&position| matches(position))
    }

    fn has_name(&self, name: &str) -> bool {
        self.names.contains_key(name)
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
        stock_kind: StockModelKind::of(model),
        mtime,
    }
}

fn same_names_identity(left: &ModelIdentity, right: &ModelIdentity) -> bool {
    left.ascii_name == right.ascii_name
        && left.schema.kind == right.schema.kind
        && left.ascii_fields == right.ascii_fields
}

fn same_stock_identity(left: &ModelIdentity, right: &ModelIdentity) -> bool {
    left.stock_kind.is_some()
        && left.stock_kind == right.stock_kind
        && StockModelKind::from_name(&left.ascii_name) == left.stock_kind
        && StockModelKind::from_name(&right.ascii_name) == right.stock_kind
        && left.schema.kind == right.schema.kind
        && left.ascii_fields == right.ascii_fields
}

fn is_pristine_stock(model: &NoteModel) -> bool {
    let Some(kind) = StockModelKind::of(model) else {
        return false;
    };
    let stock = kind.definition();
    model.name.eq_ignore_ascii_case(stock.name.as_str())
        && model.kind == stock.kind
        && model.css == stock.css
        && model.fields == stock.fields
        && model.templates == stock.templates
        && model.sort_field_index == stock.sort_field_index
        && model.field_tags == stock.field_tags
        && model.template_ordinals == stock.template_ordinals
        && model.original_stock_kind == stock.original_stock_kind
        && stock_latex_intact(model)
}
fn stock_latex_intact(model: &NoteModel) -> bool {
    let Some(raw) = model.raw_json.as_deref() else {
        return true;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    [
        ("latexPre", STOCK_LATEX_PRE),
        ("latexPost", STOCK_LATEX_POST),
    ]
    .into_iter()
    .all(|(key, expected)| match parsed.get(key) {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.as_str() == expected,
        Some(_) => false,
    })
}

struct ModelCandidate<'a> {
    source: &'a NoteModel,
    identity: &'a ModelIdentity,
    original: i64,
}

impl ModelCandidate<'_> {
    fn conflicts_with(&self, destination: &[NoteModel]) -> bool {
        let opposite = match self.source.kind {
            NoteKind::Normal => NoteKind::Cloze,
            NoteKind::Cloze => NoteKind::Normal,
        };
        destination.iter().any(|model| {
            model.kind == opposite
                && model.name.eq_ignore_ascii_case(&self.source.name)
        })
    }
}

struct ModelMatch<'a, 'c> {
    candidate: &'c ModelCandidate<'a>,
    position: usize,
    target_id: i64,
    stock_match: bool,
    compatible: bool,
    will_update: bool,
}

struct ModelMergeResult {
    template_map: BTreeMap<i64, i64>,
    committed: Option<NoteModel>,
}

struct FinalizeEntry<'a> {
    source_id: i64,
    target_id: i64,
    source_model: &'a NoteModel,
}

struct ModelMerger<'a> {
    destination: &'a mut Vec<NoteModel>,
    source: &'a Metadata,
    identities: Vec<ModelIdentity>,
    index: ModelIndex,
    used: HashSet<i64>,
    mapping: BTreeMap<i64, i64>,
    effective_mtimes: BTreeMap<i64, i64>,
    state: &'a mut MergeState,
}

impl ModelMerger<'_> {
    fn run(mut self) -> Result<BTreeMap<i64, i64>, FormatError> {
        let incoming = self.source.models.clone();
        for incoming_model in &incoming {
            self.merge_one(incoming_model)?;
        }
        self.finalize_maps();
        Ok(self.mapping)
    }

    fn merge_one(&mut self, incoming: &NoteModel) -> Result<(), FormatError> {
        let mut source = incoming.clone();
        self.state.remap_model_decks(&mut source);
        let source_identity = model_identity(&source);
        let original = source_identity.original_id.unwrap_or(source.id);
        let candidate = ModelCandidate {
            source: &source,
            identity: &source_identity,
            original,
        };
        let position = self.find_match(&candidate);
        if source.kind == NoteKind::Cloze {
            self.state.mark_cloze_model(source.id);
        }
        if let Some(matched) = position {
            return self.merge_matching(&candidate, matched);
        }
        let conflicting = candidate.conflicts_with(self.destination);
        let id = self.insert_new(&candidate, conflicting)?;
        let _ = self.mapping.insert(source.id, id);
        Ok(())
    }

    fn find_match(&self, candidate: &ModelCandidate<'_>) -> Option<usize> {
        let direct = self.index.first_id(candidate.source.id);
        let direct_match = direct
            .is_some_and(|position| self.direct_matches(position, candidate));
        if direct_match {
            return direct;
        }
        if candidate.source.kind == NoteKind::Cloze {
            return None;
        }
        let sibling = self.index.first_original_with_schema(
            candidate.original,
            &candidate.identity.schema,
        );
        let former_id = self.index.first_id_with_schema(
            candidate.original,
            &candidate.identity.schema,
        );
        let same_name = self.first_same_name(candidate);
        let same_stock = self.identities.iter().position(|identity| {
            same_stock_identity(identity, candidate.identity)
        });
        sibling
            .or(former_id)
            .or(same_name)
            .or(same_stock)
            .or_else(|| self.fallback_match(direct, candidate))
    }

    fn direct_matches(
        &self,
        position: usize,
        candidate: &ModelCandidate<'_>,
    ) -> bool {
        self.identities.get(position).is_some_and(|target| {
            same_names_identity(target, candidate.identity)
                || target.schema == candidate.identity.schema
        })
    }

    fn fallback_match(
        &self,
        direct: Option<usize>,
        candidate: &ModelCandidate<'_>,
    ) -> Option<usize> {
        if !self.state.options.merge_notetypes {
            return None;
        }
        direct.or_else(|| self.index.first_original_or_id(candidate.original))
    }

    fn first_same_name(&self, candidate: &ModelCandidate<'_>) -> Option<usize> {
        self.index.first_named_position(
            &candidate.identity.ascii_name,
            |position| {
                self.identity_has_schema(position, &candidate.identity.schema)
            },
        )
    }

    fn identity_has_schema(&self, position: usize, schema: &SchemaKey) -> bool {
        self.identities
            .get(position)
            .is_some_and(|identity| identity.schema.as_ref() == schema)
    }

    fn insert_new(
        &mut self,
        candidate: &ModelCandidate<'_>,
        conflicting: bool,
    ) -> Result<i64, FormatError> {
        if conflicting {
            self.state.count_notetype(NotetypeCount::Conflicting)?;
        } else {
            self.state.count_notetype(NotetypeCount::New)?;
        }
        let id = claim_id(self.state, &mut self.used, candidate.source.id)?;
        let mut added = candidate.source.clone();
        added.id = id;
        set_original_id(&mut added, candidate.original);
        added.name = unique_model_name(&self.index, &added.name);
        set_requirements(&mut added);
        set_field_tags(&mut added);
        let accepted = candidate.identity.mtime;
        let _ = self.effective_mtimes.insert(id, accepted);
        self.state.accept_mtime(id, accepted);
        let source = self.source;
        let templates = identity_templates(candidate.source);
        self.state.record_template_overrides(
            &source.template_blobs,
            &TemplateBlobTarget {
                old_id: candidate.source.id,
                new_id: id,
                ord_map: &templates,
            },
        );
        self.state.mark_model_changed(id);
        self.push_model(added);
        Ok(id)
    }

    fn merge_matching(
        &mut self,
        candidate: &ModelCandidate<'_>,
        position: usize,
    ) -> Result<(), FormatError> {
        let Some(target) = self.destination.get(position) else {
            return Ok(());
        };
        let target_id = target.id;
        let _ = self.mapping.insert(candidate.source.id, target_id);
        let stock_match =
            self.identities.get(position).is_some_and(|identity| {
                same_stock_identity(identity, candidate.identity)
            });
        let compatible = templates_match(target, candidate.source)
            && self.identities.get(position).is_some_and(|identity| {
                identity.schema == candidate.identity.schema
                    || same_names_identity(identity, candidate.identity)
                    || stock_match
            });
        let kind_conflict = target.kind != candidate.source.kind;
        if kind_conflict || (!compatible && !self.state.options.merge_notetypes)
        {
            let id = self.insert_new(candidate, false)?;
            let _ = self.mapping.insert(candidate.source.id, id);
            return Ok(());
        }
        let accepted = candidate.identity.mtime;
        let will_update = should_update(
            self.state.options.update_notetypes,
            self.effective_mtimes
                .get(&target_id)
                .copied()
                .unwrap_or_default(),
            accepted,
        );
        let plan = ModelMatch {
            candidate,
            position,
            target_id,
            stock_match,
            compatible,
            will_update,
        };
        let result = self.plan_update(&plan);
        self.apply_result(&plan, result)
    }

    fn plan_update(&mut self, plan: &ModelMatch<'_, '_>) -> ModelMergeResult {
        if plan.compatible {
            return self.compatible_update(plan);
        }
        self.incompatible_update(plan)
    }

    fn compatible_update(
        &mut self,
        plan: &ModelMatch<'_, '_>,
    ) -> ModelMergeResult {
        let candidate = plan.candidate;
        let Some(target) = self.destination.get(plan.position) else {
            return ModelMergeResult {
                template_map: BTreeMap::new(),
                committed: None,
            };
        };
        let identity = self.identities.get(plan.position);
        let foreign_stock = plan.stock_match
            && candidate.source.id != plan.target_id
            && identity.and_then(|entry| entry.original_id)
                != Some(candidate.original);
        let pristine_stock = plan.stock_match
            && identity.and_then(|entry| entry.original_id).is_none()
            && is_pristine_stock(target);
        let adopt = plan.will_update
            || ((foreign_stock || pristine_stock)
                && self.state.options.update_notetypes
                    != UpdateCondition::Never);
        if adopt {
            let mut updated = candidate.source.clone();
            updated.id = plan.target_id;
            updated.name.clone_from(&target.name);
            set_original_id(&mut updated, candidate.original);
            let template_map = identity_templates(&updated);
            return ModelMergeResult {
                template_map,
                committed: Some(updated),
            };
        }
        let template_map = existing_templates(target, candidate.source);
        let restrict = !target.templates.is_empty();
        if restrict {
            self.state.restrict_templates(candidate.source.id);
        }
        ModelMergeResult {
            template_map,
            committed: None,
        }
    }

    fn incompatible_update(
        &mut self,
        plan: &ModelMatch<'_, '_>,
    ) -> ModelMergeResult {
        let candidate = plan.candidate;
        let Some(target) = self.destination.get(plan.position) else {
            return ModelMergeResult {
                template_map: BTreeMap::new(),
                committed: None,
            };
        };
        if plan.will_update {
            let mut updated = target.clone();
            let (_, templates) =
                merge_model_ords(&mut updated, candidate.source);
            updated.id = plan.target_id;
            updated.name.clone_from(&target.name);
            set_original_id(&mut updated, candidate.original);
            return ModelMergeResult {
                template_map: templates,
                committed: Some(updated),
            };
        }
        let template_map = existing_templates(target, candidate.source);
        let restrict = !target.templates.is_empty();
        if restrict {
            self.state.restrict_templates(candidate.source.id);
        }
        ModelMergeResult {
            template_map,
            committed: None,
        }
    }

    fn apply_result(
        &mut self,
        plan: &ModelMatch<'_, '_>,
        result: ModelMergeResult,
    ) -> Result<(), FormatError> {
        let candidate = plan.candidate;
        if let Some(mut updated) = result.committed {
            self.state.set_template_maps(
                candidate.source.id,
                result.template_map.clone(),
            );
            let accepted = candidate.identity.mtime;
            set_model_mtime(&mut updated, accepted);
            set_requirements(&mut updated);
            set_field_tags(&mut updated);
            self.replace_model(plan.position, updated);
            self.state.mark_model_changed(plan.target_id);
            let _ = self.effective_mtimes.insert(plan.target_id, accepted);
            self.state.accept_mtime(plan.target_id, accepted);
            let source = self.source;
            self.state.record_template_overrides(
                &source.template_blobs,
                &TemplateBlobTarget {
                    old_id: candidate.source.id,
                    new_id: plan.target_id,
                    ord_map: &result.template_map,
                },
            );
            self.state.count_notetype(NotetypeCount::Updated)?;
        } else {
            self.state
                .set_template_maps(candidate.source.id, result.template_map);
            self.state.count_notetype(NotetypeCount::Duplicate)?;
        }
        Ok(())
    }

    fn finalize_maps(&mut self) {
        let mapping = mem::take(&mut self.mapping);
        let source = self.source;
        let sources: BTreeMap<i64, &NoteModel> = source
            .models
            .iter()
            .map(|model| (model.id, model))
            .collect();
        let entries: Vec<FinalizeEntry<'_>> = mapping
            .iter()
            .filter_map(|(source_id, target_id)| {
                sources.get(source_id).map(|source_model| FinalizeEntry {
                    source_id: *source_id,
                    target_id: *target_id,
                    source_model,
                })
            })
            .collect();
        for entry in &entries {
            self.finalize_entry(entry);
        }
        self.mapping = mapping;
    }

    fn finalize_entry(&mut self, entry: &FinalizeEntry<'_>) {
        let Some(position) = self.index.first_id(entry.target_id) else {
            return;
        };
        let Some(target) = self.destination.get(position) else {
            return;
        };
        let field_map = final_field_map(target, entry.source_model);
        let sort_field = usize::from(target.sort_field_index);
        let templates = existing_templates(target, entry.source_model);
        self.state.record_model_maps(super::ModelMapping {
            source_id: entry.source_id,
            field_map,
            sort_field,
            templates,
        });
    }

    fn push_model(&mut self, model: NoteModel) {
        let position = self.destination.len();
        let identity = model_identity(&model);
        self.index.insert(&ModelSlot {
            position,
            id: model.id,
            identity: &identity,
        });
        self.identities.push(identity);
        self.destination.push(model);
    }

    fn replace_model(&mut self, position: usize, model: NoteModel) {
        let Some(old_id) = self.destination.get(position).map(|model| model.id)
        else {
            return;
        };
        let Some(old_identity) = self.identities.get(position).cloned() else {
            return;
        };
        let new_identity = model_identity(&model);
        self.index.remove(&ModelSlot {
            position,
            id: old_id,
            identity: &old_identity,
        });
        let new_id = model.id;
        if let Some(slot) = self.destination.get_mut(position) {
            *slot = model;
        }
        if let Some(slot) = self.identities.get_mut(position) {
            *slot = new_identity.clone();
        }
        self.index.insert(&ModelSlot {
            position,
            id: new_id,
            identity: &new_identity,
        });
    }
}

pub(super) fn merge_models(
    destination: &mut Vec<NoteModel>,
    source: &Metadata,
    state: &mut MergeState,
) -> Result<BTreeMap<i64, i64>, FormatError> {
    let effective_mtimes: BTreeMap<i64, i64> = destination
        .iter()
        .map(|model| (model.id, raw_stamps(model.raw_json.as_deref()).1))
        .collect();
    let used: HashSet<i64> = destination.iter().map(|model| model.id).collect();
    let (identities, index) = ModelIndex::build(destination);
    ModelMerger {
        destination,
        source,
        identities,
        index,
        used,
        mapping: BTreeMap::new(),
        effective_mtimes,
        state,
    }
    .run()
}

fn remap_model_decks(model: &mut NoteModel, deck_map: &BTreeMap<i64, i64>) {
    with_raw_object(model, false, |object| {
        remap_number(object, "did", deck_map);
        let Some(templates) =
            object.get_mut("tmpls").and_then(Value::as_array_mut)
        else {
            return;
        };
        remap_template_decks(templates, deck_map);
    });
}

fn remap_template_decks(
    templates: &mut [Value],
    deck_map: &BTreeMap<i64, i64>,
) {
    for template in templates {
        if let Some(object) = template.as_object_mut() {
            remap_number(object, "did", deck_map);
        }
    }
}

fn unique_model_name(index: &ModelIndex, name: &str) -> String {
    let mut candidate = name.to_owned();
    while index.has_name(&ascii_lower(&candidate)) {
        candidate.push('+');
    }
    candidate
}

fn with_raw_object(
    model: &mut NoteModel,
    empty_on_invalid: bool,
    mutate: impl FnOnce(&mut Map<String, Value>),
) {
    let parsed = model
        .raw_json
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let mut entry = match parsed {
        Some(entry) => entry,
        None if empty_on_invalid => Value::Object(Map::new()),
        None => return,
    };
    if let Some(object) = entry.as_object_mut() {
        mutate(object);
        model.raw_json = serde_json::to_string(&entry).ok();
    }
}

fn set_original_id(model: &mut NoteModel, id: i64) {
    with_raw_object(model, true, |object| {
        let _ = object.insert("originalId".to_owned(), json!(id));
    });
}

enum TemplateToken<'a> {
    Text,
    Replacement(&'a str),
    OpenConditional(&'a str),
    OpenNegated(&'a str),
    CloseConditional(&'a str),
}

enum TemplateNode {
    Replacement(String),
    Conditional {
        key: String,
        negated: bool,
        children: Vec<Self>,
    },
}

#[derive(Clone, Copy)]
enum TemplateMode {
    Standard,
    LegacyAlt,
}

impl TemplateMode {
    const fn delimiters(self) -> (&'static str, &'static str) {
        match self {
            Self::Standard => ("{{", "}}"),
            Self::LegacyAlt => ("<%", "%>"),
        }
    }
}

fn parse_template(format: &str) -> Option<Vec<TemplateNode>> {
    let (mut rest, mode) = if format.trim_start().starts_with("{{=<% %>=}}") {
        (
            format.trim_start().trim_start_matches("{{=<% %>=}}"),
            TemplateMode::LegacyAlt,
        )
    } else {
        (format, TemplateMode::Standard)
    };
    let mut tokens = Vec::new();
    while let Some((after, token)) = next_template_token(rest, mode) {
        tokens.push(token);
        rest = after;
    }
    let mut position = 0;
    parse_template_nodes(&tokens, &mut position, None)
}

enum Marker {
    Handlebar(usize),
    Comment(usize),
}

enum TemplateStep<'a> {
    Stop,
    Continue(usize),
    Done(&'a str, TemplateToken<'a>),
}

fn next_marker(input: &str, cursor: usize, start: &str) -> Option<Marker> {
    let rest = input.get(cursor..)?;
    let handlebar_at = rest.find(start).map(|at| at.saturating_add(cursor));
    let comment_at = rest.find("<!--").map(|at| at.saturating_add(cursor));
    match (handlebar_at, comment_at) {
        (Some(handlebar), Some(comment)) if comment <= handlebar => {
            Some(Marker::Comment(comment))
        }
        (Some(handlebar), _) => Some(Marker::Handlebar(handlebar)),
        (None, Some(comment)) => Some(Marker::Comment(comment)),
        (None, None) => None,
    }
}

fn skip_comment(input: &str, start: usize) -> Option<usize> {
    let rest = input.get(start..)?;
    let length = rest.find("-->")?;
    Some(start.saturating_add(length).saturating_add(3))
}

fn handlebar_step(
    input: &str,
    next: usize,
    mode: TemplateMode,
) -> TemplateStep<'_> {
    let (start, end) = mode.delimiters();
    let Some(rest) = input.get(next..) else {
        return TemplateStep::Stop;
    };
    if let Some((after, token)) = handlebar_token(rest, start, end) {
        return if next == 0 {
            TemplateStep::Done(after, token)
        } else {
            TemplateStep::Done(rest, TemplateToken::Text)
        };
    }
    TemplateStep::Continue(next.saturating_add(start.len()))
}

fn template_step(
    input: &str,
    cursor: usize,
    mode: TemplateMode,
) -> TemplateStep<'_> {
    let (start, _) = mode.delimiters();
    match next_marker(input, cursor, start) {
        None => TemplateStep::Stop,
        Some(Marker::Comment(next)) => skip_comment(input, next)
            .map_or(TemplateStep::Stop, TemplateStep::Continue),
        Some(Marker::Handlebar(next)) => handlebar_step(input, next, mode),
    }
}

fn next_template_token(
    input: &str,
    mode: TemplateMode,
) -> Option<(&str, TemplateToken<'_>)> {
    if input.is_empty() {
        return None;
    }
    let mut cursor = 0;
    while cursor < input.len() {
        match template_step(input, cursor, mode) {
            TemplateStep::Stop => break,
            TemplateStep::Continue(next) => cursor = next,
            TemplateStep::Done(rest, token) => return Some((rest, token)),
        }
    }
    Some(("", TemplateToken::Text))
}

fn handlebar_token<'a>(
    rest: &'a str,
    start: &str,
    end: &str,
) -> Option<(&'a str, TemplateToken<'a>)> {
    let body = rest.strip_prefix(start)?;
    let length = body.find(end)?;
    let after = body.get(length.saturating_add(end.len())..)?;
    Some((after, classify_handle(body.get(..length)?)))
}

fn classify_handle(body: &str) -> TemplateToken<'_> {
    let start = body.trim_start_matches('{').trim();
    if start.len() < 2 {
        return TemplateToken::Replacement(start);
    }
    let mut chars = start.chars();
    let Some(first) = chars.next() else {
        return TemplateToken::Replacement(start);
    };
    let rest = chars.as_str();
    match first {
        '#' => TemplateToken::OpenConditional(rest.trim_start()),
        '/' => TemplateToken::CloseConditional(rest.trim_start()),
        '^' => TemplateToken::OpenNegated(rest.trim_start()),
        _ => TemplateToken::Replacement(start),
    }
}

fn parse_template_nodes<'a>(
    tokens: &[TemplateToken<'a>],
    position: &mut usize,
    open: Option<&'a str>,
) -> Option<Vec<TemplateNode>> {
    let mut nodes = Vec::new();
    while let Some(token) = tokens.get(*position) {
        *position = position.saturating_add(1);
        match token {
            TemplateToken::Text => (),
            TemplateToken::Replacement(body) => {
                let key = body.rsplit(':').next().unwrap_or_default();
                nodes.push(TemplateNode::Replacement(key.to_owned()));
            }
            TemplateToken::OpenConditional(key) => {
                let children =
                    parse_template_nodes(tokens, position, Some(key))?;
                nodes.push(TemplateNode::Conditional {
                    key: (*key).to_owned(),
                    negated: false,
                    children,
                });
            }
            TemplateToken::OpenNegated(key) => {
                let children =
                    parse_template_nodes(tokens, position, Some(key))?;
                nodes.push(TemplateNode::Conditional {
                    key: (*key).to_owned(),
                    negated: true,
                    children,
                });
            }
            TemplateToken::CloseConditional(key) => {
                return (open == Some(*key)).then_some(nodes);
            }
        }
    }
    if open.is_some() { None } else { Some(nodes) }
}

fn template_renders(nodes: &[TemplateNode], nonempty: &BTreeSet<&str>) -> bool {
    !template_is_blank(nodes, nonempty)
}

fn template_is_blank(
    nodes: &[TemplateNode],
    nonempty: &BTreeSet<&str>,
) -> bool {
    nodes
        .iter()
        .all(|node| template_node_is_blank(node, nonempty))
}

fn template_node_is_blank(
    node: &TemplateNode,
    nonempty: &BTreeSet<&str>,
) -> bool {
    match node {
        TemplateNode::Replacement(key) => !nonempty.contains(key.as_str()),
        TemplateNode::Conditional {
            key,
            negated,
            children,
        } => {
            if !negated && !nonempty.contains(key.as_str()) {
                return true;
            }
            template_is_blank(children, nonempty)
        }
    }
}

fn template_requirements(
    parsed: Option<&[TemplateNode]>,
    fields: &BTreeMap<&str, u16>,
) -> (&'static str, Vec<u16>) {
    let Some(nodes) = parsed else {
        return ("none", Vec::new());
    };
    let mut single = BTreeSet::new();
    for name in fields.keys() {
        let nonempty = BTreeSet::from([*name]);
        if template_renders(nodes, &nonempty)
            && let Some(ord) = fields.get(name)
        {
            let _ = single.insert(*ord);
        }
    }
    if !single.is_empty() {
        return ("any", single.into_iter().collect());
    }
    let mut nonempty: BTreeSet<&str> = fields.keys().copied().collect();
    let mut ords: BTreeSet<u16> = fields.values().copied().collect();
    for (name, ord) in fields {
        let _ = nonempty.remove(name);
        if template_renders(nodes, &nonempty) {
            let _ = ords.remove(ord);
        }
        let _ = nonempty.insert(name);
    }
    if !ords.is_empty() && template_renders(nodes, &nonempty) {
        ("all", ords.into_iter().collect())
    } else {
        ("none", Vec::new())
    }
}

fn set_requirements(model: &mut NoteModel) {
    let fields: BTreeMap<&str, u16> = model
        .fields
        .iter()
        .enumerate()
        .map(|(ord, name)| {
            (name.as_str(), u16::try_from(ord).unwrap_or_default())
        })
        .collect();
    let requirements: Vec<Value> = model
        .templates
        .iter()
        .enumerate()
        .map(|(ord, template)| {
            let parsed = parse_template(&template.question_format);
            let (kind, ords) =
                template_requirements(parsed.as_deref(), &fields);
            json!([ord, kind, ords])
        })
        .collect();
    with_raw_object(model, false, |object| {
        let _ = object.insert("req".to_owned(), Value::Array(requirements));
    });
}

fn set_field_tags(model: &mut NoteModel) {
    let Some(raw) = model.raw_json.as_deref() else {
        return;
    };
    let Ok(entry) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let Some(fields) = entry.get("flds").and_then(Value::as_array) else {
        return;
    };
    model.field_tags = fields
        .iter()
        .map(|field| {
            field
                .get("tag")
                .and_then(Value::as_u64)
                .and_then(|tag| u32::try_from(tag).ok())
        })
        .collect();
}

fn templates_match(target: &NoteModel, source: &NoteModel) -> bool {
    target.templates.len() == source.templates.len()
        && target.templates.iter().zip(source.templates.iter()).all(
            |(target_template, source_template)| {
                target_template
                    .name
                    .eq_ignore_ascii_case(&source_template.name)
                    && target_template.ord == source_template.ord
            },
        )
}

fn set_model_mtime(model: &mut NoteModel, mtime: i64) {
    with_raw_object(model, false, |object| {
        let _ = object.insert("mod".to_owned(), json!(mtime));
    });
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
