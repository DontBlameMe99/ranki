use std::collections::BTreeMap;
use std::collections::BTreeSet;

use ranki_model::NoteModel;

use super::TemplateBlobMap;
use super::notes::FieldMap;

pub(super) fn final_field_map(
    target: &NoteModel,
    source: &NoteModel,
) -> FieldMap {
    let mut positions = Vec::with_capacity(source.fields.len());
    for field in &source.fields {
        let position = target
            .fields
            .iter()
            .position(|existing| existing.eq_ignore_ascii_case(field))
            .and_then(|position| u16::try_from(position).ok());
        positions.push(position);
    }
    FieldMap {
        positions,
        len: target.fields.len(),
    }
}

pub(super) struct TemplateBlobTarget<'a> {
    pub(super) old_id: i64,
    pub(super) new_id: i64,
    pub(super) ord_map: &'a BTreeMap<i64, i64>,
}

pub(super) fn record_template_blobs(
    overrides: &mut TemplateBlobMap,
    blobs: &TemplateBlobMap,
    target: &TemplateBlobTarget<'_>,
) {
    for ((ntid, ord), blob) in blobs {
        if *ntid == target.old_id {
            let target_ord = target.ord_map.get(ord).copied().unwrap_or(*ord);
            let _ = overrides.insert((target.new_id, target_ord), blob.clone());
        }
    }
}

pub(super) fn existing_templates(
    target: &NoteModel,
    source: &NoteModel,
) -> BTreeMap<i64, i64> {
    let mut map = BTreeMap::new();
    for (position, template) in source.templates.iter().enumerate() {
        if let Some(new_ord) = target.templates.iter().position(|existing| {
            existing.name.eq_ignore_ascii_case(&template.name)
        }) {
            let old_ord =
                source.template_ordinals.get(position).copied().unwrap_or(0);
            let committed_ord = target.templates.get(new_ord).map_or_else(
                || u16::try_from(new_ord).unwrap_or(u16::MAX),
                |entry| entry.ord,
            );
            let _ = map.insert(i64::from(old_ord), i64::from(committed_ord));
        }
    }
    map
}

pub(super) fn identity_templates(model: &NoteModel) -> BTreeMap<i64, i64> {
    let ords = if model.template_ordinals.len() == model.templates.len() {
        model.template_ordinals.clone()
    } else {
        model
            .templates
            .iter()
            .map(|template| template.ord)
            .collect()
    };
    ords.into_iter()
        .map(|ord| (i64::from(ord), i64::from(ord)))
        .collect()
}

fn available_template_ord(used_ords: &mut BTreeSet<u16>) -> u16 {
    let mut candidate = 0_u16;
    while used_ords.contains(&candidate) {
        candidate = candidate.saturating_add(1);
    }
    let _ = used_ords.insert(candidate);
    candidate
}

pub(super) fn merge_model_ords(
    target: &mut NoteModel,
    source: &NoteModel,
) -> (FieldMap, BTreeMap<i64, i64>) {
    let positions = source
        .fields
        .iter()
        .map(|field| {
            target
                .fields
                .iter()
                .position(|existing| existing.eq_ignore_ascii_case(field))
                .or_else(|| {
                    let ord = target.fields.len();
                    target.fields.push(field.clone());
                    Some(ord)
                })
                .and_then(|position| u16::try_from(position).ok())
        })
        .collect();
    let field_map = FieldMap {
        positions,
        len: target.fields.len(),
    };
    let mut template_map = BTreeMap::new();
    let mut used_ords: BTreeSet<u16> = target
        .templates
        .iter()
        .map(|template| template.ord)
        .collect();
    for (position, template) in source.templates.iter().enumerate() {
        let existing = target
            .templates
            .iter()
            .find(|existing| existing.name.eq_ignore_ascii_case(&template.name))
            .map(|existing| existing.ord);
        let new_ord = existing.unwrap_or_else(|| {
            let candidate = available_template_ord(&mut used_ords);
            let mut appended = template.clone();
            appended.ord = candidate;
            target.templates.push(appended);
            candidate
        });
        let old_ord =
            source.template_ordinals.get(position).copied().unwrap_or(0);
        let _ = template_map.insert(i64::from(old_ord), i64::from(new_ord));
    }
    target.template_ordinals = target
        .templates
        .iter()
        .map(|template| template.ord)
        .collect();
    (field_map, template_map)
}
