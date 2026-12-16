use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::Hash;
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
use crate::ImportCounts;

use super::MergeState;
use super::SourceBlobs;
use super::claim_id;
use super::ords::existing_templates;
use super::ords::final_field_map;
use super::ords::identity_templates;
use super::ords::merge_model_ords;
use super::ords::record_template_blobs;
use super::raw_stamps;
use super::should_update;
use crate::UpdateCondition;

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
        identities: &[ModelIdentity],
    ) -> Option<usize> {
        self.names.get(name)?.iter().copied().find(|position| {
            let identity = &identities[*position];
            *identity.schema == *schema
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
            identities,
        );
        let same_stock = identities.iter().position(|identity| {
            same_stock_identity(identity, source_identity)
        });
        sibling
            .or(former_id)
            .or(same_name)
            .or(same_stock)
            .or_else(|| {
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
    added.name = unique_model_name(index, &added.name);
    set_requirements(&mut added);
    set_field_tags(&mut added);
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
    let stock_match =
        same_stock_identity(&identities[position], source_identity);
    let compatible = templates_match(&destination[position], source)
        && (identities[position].schema == source_identity.schema
            || same_names_identity(&identities[position], source_identity)
            || stock_match);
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
        let adopt = will_update
            || (state.options.update_notetypes == UpdateCondition::IfNewer
                && stock_match
                && model_content_differs(&destination[position], source));
        if adopt {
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
        set_requirements(&mut updated);
        set_field_tags(&mut updated);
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
            .template_maps
            .insert(*source_id, existing_templates(target, source));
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
    with_raw_object(model, false, |object| {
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
    });
}

fn unique_model_name(index: &ModelIndex, name: &str) -> String {
    let mut candidate = name.to_owned();
    while index.names.contains_key(&ascii_lower(&candidate)) {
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

fn next_template_token(
    input: &str,
    mode: TemplateMode,
) -> Option<(&str, TemplateToken<'_>)> {
    if input.is_empty() {
        return None;
    }
    let (start, end) = mode.delimiters();
    let mut cursor = 0;
    while cursor < input.len() {
        let rest = input.get(cursor..)?;
        let handlebar = rest.find(start).map(|at| at.saturating_add(cursor));
        let comment = rest.find("<!--").map(|at| at.saturating_add(cursor));
        let Some(next) = handlebar
            .map_or(comment, |at| Some(at.min(comment.unwrap_or(usize::MAX))))
        else {
            break;
        };
        if comment == Some(next) {
            let rest = input.get(next..)?;
            let Some(length) = rest.find("-->") else {
                break;
            };
            cursor = next.saturating_add(length).saturating_add(3);
            continue;
        }
        let rest = input.get(next..)?;
        if let Some((after, token)) = handlebar_token(rest, start, end) {
            return Some(if next == 0 {
                (after, token)
            } else {
                (rest, TemplateToken::Text)
            });
        }
        cursor = next.saturating_add(start.len());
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
    for node in nodes {
        match node {
            TemplateNode::Replacement(key) => {
                if nonempty.contains(key.as_str()) {
                    return false;
                }
            }
            TemplateNode::Conditional {
                key,
                negated,
                children,
            } => {
                if !negated && !nonempty.contains(key.as_str()) {
                    continue;
                }
                if !template_is_blank(children, nonempty) {
                    return false;
                }
            }
        }
    }
    true
}

fn template_requirements(
    nodes: Option<&[TemplateNode]>,
    fields: &BTreeMap<&str, u16>,
) -> (&'static str, Vec<u16>) {
    let Some(nodes) = nodes else {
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

fn normalized_raw_config(model: &NoteModel) -> Option<&[u8]> {
    model
        .raw_config
        .as_deref()
        .filter(|bytes| !bytes.is_empty())
}

fn parsed_raw(model: &NoteModel) -> Option<Value> {
    model
        .raw_json
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
}

fn raw_string(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn raw_bool(entry: &Value, key: &str) -> bool {
    entry.get(key).and_then(Value::as_bool).unwrap_or_default()
}

fn entry_value(entry: Option<&Value>, key: &str, default: Value) -> Value {
    entry
        .and_then(|value| value.get(key))
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or(default)
}

fn field_config_default(key: &str) -> Value {
    match key {
        "font" => json!("Arial"),
        "size" => json!(20),
        "id" => json!(0),
        "description" | "_rankiOther" | "_rankiUnknown" => json!(""),
        _ => json!(false),
    }
}

fn template_config_default(key: &str) -> Value {
    match key {
        "did" => Value::Null,
        "bsize" | "id" => json!(0),
        _ => json!(""),
    }
}

fn latex_values(model: &NoteModel, raw: &Value) -> (String, String, bool) {
    let mut pre = raw_string(raw, "latexPre");
    let mut post = raw_string(raw, "latexPost");
    if StockModelKind::of(model).is_some() {
        let pre_missing = raw.get("latexPre").is_none_or(Value::is_null);
        let post_missing = raw.get("latexPost").is_none_or(Value::is_null);
        if pre_missing {
            STOCK_LATEX_PRE.clone_into(&mut pre);
        }
        if post_missing {
            STOCK_LATEX_POST.clone_into(&mut post);
        }
    }
    (
        pre,
        post,
        raw_bool(raw, "latexSvg") || raw_bool(raw, "latexsvg"),
    )
}

fn model_content_differs(target: &NoteModel, source: &NoteModel) -> bool {
    if target.css != source.css
        || target.kind != source.kind
        || target.sort_field_index != source.sort_field_index
        || target.field_tags != source.field_tags
        || target.fields != source.fields
        || normalized_raw_config(target) != normalized_raw_config(source)
    {
        return true;
    }
    if target.templates.len() != source.templates.len() {
        return true;
    }
    for (target_template, source_template) in
        target.templates.iter().zip(source.templates.iter())
    {
        if target_template.name != source_template.name
            || target_template.ord != source_template.ord
            || target_template.question_format
                != source_template.question_format
            || target_template.answer_format != source_template.answer_format
        {
            return true;
        }
    }
    let (Some(target_raw), Some(source_raw)) =
        (parsed_raw(target), parsed_raw(source))
    else {
        return false;
    };
    let target_latex = latex_values(target, &target_raw);
    let source_latex = latex_values(source, &source_raw);
    if target_latex != source_latex {
        return true;
    }
    let target_fields = target_raw.get("flds").and_then(Value::as_array);
    let source_fields = source_raw.get("flds").and_then(Value::as_array);
    for ord in 0..target.fields.len() {
        let target_entry = target_fields.and_then(|fields| fields.get(ord));
        let source_entry = source_fields.and_then(|fields| fields.get(ord));
        for key in [
            "sticky",
            "rtl",
            "font",
            "size",
            "description",
            "plainText",
            "collapsed",
            "excludeFromSearch",
            "id",
            "preventDeletion",
        ] {
            if entry_value(target_entry, key, field_config_default(key))
                != entry_value(source_entry, key, field_config_default(key))
            {
                return true;
            }
        }
    }
    let target_templates = target_raw.get("tmpls").and_then(Value::as_array);
    let source_templates = source_raw.get("tmpls").and_then(Value::as_array);
    for position in 0..target.templates.len() {
        let target_entry =
            target_templates.and_then(|templates| templates.get(position));
        let source_entry =
            source_templates.and_then(|templates| templates.get(position));
        for key in ["bqfmt", "bafmt", "did", "bfont", "bsize", "id"] {
            if entry_value(target_entry, key, template_config_default(key))
                != entry_value(source_entry, key, template_config_default(key))
            {
                return true;
            }
        }
    }
    false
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
