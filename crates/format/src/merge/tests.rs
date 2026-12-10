//! Unit tests for note type merging.

use std::collections::BTreeMap;

use serde_json::Value;
use serde_json::json;

use super::models::merge_models;
use super::should_update;
use super::write::replace_proto_varint;
use super::{MergeState, SourceBlobs};
use crate::ImportOptions;
use crate::UpdateCondition;
use crate::proto::append_varint;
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
fn model_merge_adds_a_same_name_note_type_with_a_different_css() {
    let mut destination = note_models(&[
        with_css(model_json(9, "Other", Some(42)), "a"),
        with_css(model_json(6, "Copy", None), "b"),
    ]);
    let incoming = note_models(&[with_mod(
        with_css(model_json(1, "Copy", Some(42)), "c"),
        10,
    )]);
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());
    assert_eq!(mapping.get(&1), Some(&1));
    assert_eq!(destination.len(), 3);
    let mut names: Vec<&str> =
        destination.iter().map(|model| &*model.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["Copy", "Copy+", "Other"]);
}

#[test]
fn model_merge_never_reuses_a_stock_note_type() {
    let mut stock = model_json(1, "Basic", None);
    if let Some(object) = stock.as_object_mut() {
        let _ = object.insert("originalStockKind".to_owned(), json!(1));
    }
    let mut destination = note_models(&[stock]);
    let incoming = note_models(&[model_json(500, "Basic", None)]);
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());

    assert_eq!(mapping.get(&500), Some(&500));
    let mut names: Vec<&str> =
        destination.iter().map(|model| &*model.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["Basic", "Basic+"]);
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
    let mut colliding = model_json(51, "Basic", None);
    if let Some(object) = colliding.as_object_mut() {
        let _ = object.insert(
            "flds".to_owned(),
            json!([{"name": "French"}, {"name": "English"}]),
        );
    }
    let incoming = note_models(&[model_json(52, "Basic", None), colliding]);
    let mapping =
        run_merge(&mut destination, &incoming, ImportOptions::default());

    assert_eq!(mapping.get(&52), Some(&50));
    assert_eq!(mapping.get(&51), Some(&51));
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

fn with_question(mut model: Value, question: &str, fields: &[&str]) -> Value {
    let object = model.as_object_mut().unwrap();
    let _ = object.insert(
        "flds".to_owned(),
        Value::Array(
            fields
                .iter()
                .enumerate()
                .map(|(ord, name)| json!({"name": name, "ord": ord}))
                .collect(),
        ),
    );
    let _ = object.insert(
        "tmpls".to_owned(),
        json!([{"name": "Card 1", "ord": 0, "qfmt": question}]),
    );
    model
}

fn with_stored_requirements(mut model: Value, requirements: Value) -> Value {
    let object = model.as_object_mut().unwrap();
    let _ = object.insert("req".to_owned(), requirements);
    model
}

fn with_tags(mut model: Value, tags: &[Option<u32>]) -> Value {
    let names = model_field_names(&model);
    let fields = names
        .into_iter()
        .zip(tags.iter().copied())
        .enumerate()
        .map(|(ord, (name, tag))| json!({"name": name, "ord": ord, "tag": tag}))
        .collect::<Vec<_>>();
    let object = model.as_object_mut().unwrap();
    let _ = object.insert("flds".to_owned(), Value::Array(fields));
    model
}

fn model_field_names(model: &Value) -> Vec<String> {
    model
        .get("flds")
        .and_then(Value::as_array)
        .map(|fields| {
            fields
                .iter()
                .map(|field| {
                    field
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn requirements(model: &ranki_model::NoteModel) -> Value {
    let raw = model.raw_json.as_deref().expect("note type has raw json");
    serde_json::from_str::<Value>(raw).expect("raw model json")["req"].clone()
}

#[test]
fn package_requirements_come_from_the_question_template() {
    let incoming = note_models(&[
        with_stored_requirements(
            with_question(
                model_json(1, "Plain", None),
                "{{French}}",
                &["French", "English"],
            ),
            json!([[0, "all", [0]]]),
        ),
        with_stored_requirements(
            with_question(
                model_json(2, "Conditional", None),
                "{{#Rank}}{{Back}}{{/Rank}}",
                &["Rank", "Back"],
            ),
            json!([]),
        ),
        with_stored_requirements(
            with_question(
                model_json(3, "Broken", None),
                "{{#Rank}}{{Back}}",
                &["Rank", "Back"],
            ),
            json!([[0, "all", [0, 1]]]),
        ),
    ]);
    let mut destination = Vec::new();
    let _ = run_merge(&mut destination, &incoming, ImportOptions::default());

    assert_eq!(destination[0].name, "Plain");
    assert_eq!(requirements(&destination[0]), json!([[0, "any", [0]]]));
    assert_eq!(destination[1].name, "Conditional");
    assert_eq!(requirements(&destination[1]), json!([[0, "all", [0, 1]]]));
    assert_eq!(destination[2].name, "Broken");
    assert_eq!(requirements(&destination[2]), json!([[0, "none", []]]));
}

#[test]
fn imported_note_types_keep_only_the_field_tags_the_package_carries() {
    let mut cloze = with_question(
        model_json(1, "Cloze", None),
        "{{cloze:Text}}",
        &["Text", "Extra"],
    );
    if let Some(object) = cloze.as_object_mut() {
        let _ = object.insert("type".to_owned(), json!(1));
    }
    let incoming = note_models(&[
        with_tags(model_json(2, "Tagged", None), &[Some(0), Some(1)]),
        cloze,
    ]);
    let mut destination = note_models(&[with_tags(
        model_json(9, "Stock", None),
        &[Some(0), Some(1)],
    )]);
    let _ = run_merge(&mut destination, &incoming, ImportOptions::default());

    let tagged = destination
        .iter()
        .find(|model| model.name == "Tagged")
        .expect("tagged note type");
    assert_eq!(tagged.field_tags, [Some(0), Some(1)]);
    let imported_cloze = destination
        .iter()
        .find(|model| model.name == "Cloze")
        .expect("cloze note type");
    assert_eq!(imported_cloze.field_tags, [None, None]);
    assert_eq!(destination[0].field_tags, [Some(0), Some(1)]);
}
