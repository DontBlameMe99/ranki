//! Unit tests for note type merging.

use std::collections::BTreeMap;

use serde_json::Value;
use serde_json::json;

use super::decks::settings_equal;
use super::models::merge_models;
use super::should_update;
use super::write::append_varint;
use super::write::replace_proto_varint;
use super::{MergeState, SourceBlobs};
use crate::ImportOptions;
use crate::UpdateCondition;
#[test]
fn update_conditions_compare_mtimes() {
    assert!(should_update(UpdateCondition::IfNewer, 1, 2));
    assert!(!should_update(UpdateCondition::IfNewer, 2, 2));
    assert!(should_update(UpdateCondition::Always, 2, 2));
    assert!(!should_update(UpdateCondition::Never, 1, 9));
}

#[test]
fn protobuf_rewrite_keeps_unknown_fields() {
    let mut bytes = vec![0x08, 0x01];
    append_varint(&mut bytes, 5 << 3);
    append_varint(&mut bytes, 700);
    bytes.extend([0xf8, 0x03, 0x07]);
    let rewritten = replace_proto_varint(&bytes, 5, 701).unwrap();
    let mut expected = vec![0x08, 0x01];
    append_varint(&mut expected, 5 << 3);
    append_varint(&mut expected, 701);
    expected.extend([0xf8, 0x03, 0x07]);
    assert_eq!(rewritten, expected);
}

#[test]
fn presets_compare_settings_without_stamps() {
    let left = ranki_storage::preset_from_json(
        1,
        &json!({"name": "Default", "new": {"perDay": 20}}),
        true,
    );
    let mut right = left.clone();
    right.id = 9;
    right.name = "Other".to_owned();
    right.mtime_secs = 100;
    assert!(settings_equal(&left, &right));
}

#[test]
fn model_merge_uses_id_before_schema_and_original_id() {
    let target = ranki_storage::models_from_json(
        &json!({
            "50": {"id": 50, "name": "Basic", "type": 0, "mod": 0, "sortf": 0,
                   "flds": [{"name": "Front"}, {"name": "Back"}],
                   "tmpls": [{"name": "Card 1", "ord": 0, "qfmt": "{{Front}}"}],
                   "css": ""}
        })
        .to_string(),
    )
    .unwrap();
    let incoming = ranki_storage::models_from_json(
        &json!({
            "1": {"id": 1, "name": "Copy", "type": 0, "mod": 10, "sortf": 0,
                  "flds": [{"name": "Front"}, {"name": "Back"}],
                  "tmpls": [{"name": "Card 1", "ord": 0, "qfmt": "{{Front}}"}],
                  "css": "", "originalId": 50}
        })
        .to_string(),
    )
    .unwrap();
    let mut destination = target;
    let mut state = MergeState::new_for_test(ImportOptions::default());
    let blobs = SourceBlobs::default();
    let mapping = merge_models(
        &mut destination,
        &incoming,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &blobs,
        &mut state,
    )
    .unwrap();
    assert_eq!(mapping.get(&1), Some(&50));
    assert_eq!(destination.len(), 1);
}
fn model_json(id: i64, name: &str, original_id: Option<i64>) -> Value {
    let mut model = json!({
        "id": id,
        "name": name,
        "type": 0,
        "mod": 0,
        "usn": 0,
        "sortf": 0,
        "did": 1,
        "flds": [{"name": "Front", "ord": 0}, {"name": "Back", "ord": 1}],
        "tmpls": [{"name": "Card 1", "ord": 0, "qfmt": "{{Front}}"}],
        "css": "",
    });
    if let Some(original) = original_id {
        let object = model.as_object_mut().unwrap();
        let _ = object.insert("originalId".to_owned(), json!(original));
    }
    model
}

fn with_css(mut model: Value, css: &str) -> Value {
    let object = model.as_object_mut().unwrap();
    let _ = object.insert("css".to_owned(), json!(css));
    model
}

fn with_mod(mut model: Value, mtime: i64) -> Value {
    let object = model.as_object_mut().unwrap();
    let _ = object.insert("mod".to_owned(), json!(mtime));
    model
}

fn note_models(values: &[Value]) -> Vec<ranki_model::NoteModel> {
    let mut entries = serde_json::Map::new();
    for value in values {
        let id = value["id"].as_i64().unwrap();
        let _ = entries.insert(id.to_string(), value.clone());
    }
    ranki_storage::models_from_json(&Value::Object(entries).to_string())
        .unwrap()
}

fn run_merge(
    destination: &mut Vec<ranki_model::NoteModel>,
    incoming: &[ranki_model::NoteModel],
    options: ImportOptions,
) -> BTreeMap<i64, i64> {
    let mut state = MergeState::new_for_test(options);
    merge_models(
        destination,
        incoming,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &SourceBlobs::default(),
        &mut state,
    )
    .unwrap()
}

#[test]
fn model_merge_prefers_sibling_over_former_id_and_same_name() {
    let mut destination = note_models(&[
        model_json(10, "Sibling", Some(5)),
        model_json(5, "Former", None),
        with_css(model_json(6, "Copy", None), "different"),
    ]);
    let incoming = note_models(&[with_mod(model_json(1, "Copy", Some(5)), 10)]);
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());
    assert_eq!(mapping.get(&1), Some(&10));
    assert_eq!(destination.len(), 3);
}

#[test]
fn model_merge_prefers_former_id_over_same_name() {
    let mut destination = note_models(&[
        model_json(5, "Former", None),
        with_css(model_json(6, "Copy", None), "different"),
    ]);
    let incoming = note_models(&[with_mod(model_json(1, "Copy", Some(5)), 10)]);
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());
    assert_eq!(mapping.get(&1), Some(&5));
    assert_eq!(destination.len(), 2);
}

#[test]
fn model_merge_prefers_same_name_over_merge_fallback() {
    let mut destination = note_models(&[
        with_css(model_json(9, "Other", Some(42)), "a"),
        with_css(model_json(6, "Copy", None), "b"),
    ]);
    let incoming = note_models(&[with_mod(
        with_css(model_json(1, "Copy", Some(42)), "c"),
        10,
    )]);
    let options = ImportOptions {
        merge_notetypes: true,
        ..ImportOptions::default()
    };
    let mapping = run_merge(&mut destination, &incoming, options);
    assert_eq!(mapping.get(&1), Some(&6));
    assert_eq!(destination.len(), 2);
}

#[test]
fn model_merge_direct_match_is_only_a_merge_fallback() {
    let mut destination =
        note_models(&[with_css(model_json(1, "Other", None), "target")]);
    let incoming = note_models(&[with_mod(
        with_css(model_json(1, "Copy", None), "source"),
        10,
    )]);
    let strict =
        run_merge(&mut destination, &incoming, ImportOptions::default());
    assert_eq!(strict.get(&1), Some(&1000));
    assert_eq!(destination.len(), 2);

    let mut destination =
        note_models(&[with_css(model_json(1, "Other", None), "target")]);
    let options = ImportOptions {
        merge_notetypes: true,
        ..ImportOptions::default()
    };
    let merged = run_merge(&mut destination, &incoming, options);
    assert_eq!(merged.get(&1), Some(&1));
    assert_eq!(destination.len(), 1);
}

#[test]
fn model_merge_falls_back_to_original_id_and_former_id() {
    let incoming =
        note_models(&[with_mod(model_json(1, "Copy", Some(42)), 10)]);
    let options = ImportOptions {
        merge_notetypes: true,
        ..ImportOptions::default()
    };

    let mut destination =
        note_models(&[with_css(model_json(9, "Other", Some(42)), "a")]);
    let by_original = run_merge(&mut destination, &incoming, options);
    assert_eq!(by_original.get(&1), Some(&9));

    let mut destination =
        note_models(&[with_css(model_json(42, "Other", None), "a")]);
    let by_id = run_merge(&mut destination, &incoming, options);
    assert_eq!(by_id.get(&1), Some(&42));
}

#[test]
fn new_model_with_a_taken_name_gets_a_plus_suffix() {
    let mut destination = note_models(&[model_json(50, "basic", None)]);
    let mut colliding = model_json(1, "Basic", None);
    if let Some(object) = colliding.as_object_mut() {
        let _ = object.insert(
            "flds".to_owned(),
            json!([{"name": "French"}, {"name": "English"}]),
        );
    }
    let incoming = note_models(&[model_json(2, "Basic", None), colliding]);
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());

    assert_eq!(mapping.get(&2), Some(&50));
    assert_eq!(destination[0].name, "basic");
    let mut names: Vec<&str> =
        destination.iter().map(|model| &*model.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["Basic+", "basic"]);
}

#[test]
fn model_merge_does_not_fallback_for_cloze_models() {
    let mut destination =
        note_models(&[with_css(model_json(42, "Other", None), "a")]);
    let mut cloze = model_json(1, "Cloze", Some(42));
    let object = cloze.as_object_mut().unwrap();
    let _ = object.insert("type".to_owned(), json!(1));
    let incoming = note_models(&[with_mod(cloze, 10)]);
    let options = ImportOptions {
        merge_notetypes: true,
        ..ImportOptions::default()
    };
    let mapping = run_merge(&mut destination, &incoming, options);
    assert_eq!(mapping.get(&1), Some(&1));
    assert_eq!(destination.len(), 2);
}

#[test]
fn model_merge_indexes_added_and_updated_models() {
    let incoming = note_models(&[
        model_json(1, "Twin", Some(77)),
        model_json(2, "Twin", Some(77)),
        with_mod(model_json(3, "Twin", Some(77)), 10),
        model_json(4, "Twin", Some(77)),
    ]);
    let mut destination = Vec::new();
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());
    assert_eq!(mapping.len(), 4);
    assert_eq!(mapping.get(&1), Some(&1));
    assert_eq!(mapping.get(&2), Some(&1));
    assert_eq!(mapping.get(&3), Some(&1));
    assert_eq!(mapping.get(&4), Some(&1));
    assert_eq!(destination.len(), 1);
}

#[test]
fn model_merge_handles_many_unique_models() {
    let values = (1..=1000)
        .map(|id| model_json(id, &format!("Model {id}"), None))
        .collect::<Vec<_>>();
    let incoming = note_models(&values);
    let mut destination = Vec::new();
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());
    assert_eq!(mapping.len(), 1000);
    assert_eq!(destination.len(), 1000);
}
