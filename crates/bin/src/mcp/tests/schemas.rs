//! Tool input schema shapes and the validation of supplied values.

use std::path::PathBuf;

use rmcp::schemars::schema_for;
use serde_json::json;

use super::assert_schema_descriptions;
use crate::mcp::inputs::AddNoteInput;
use crate::mcp::inputs::AnswerCardInput;
use crate::mcp::inputs::CreateDeckInput;
use crate::mcp::inputs::DueCardsInput;
use crate::mcp::inputs::FindCardsInput;
use crate::mcp::inputs::GetCardsInput;
use crate::mcp::inputs::GetDeckConfigInput;
use crate::mcp::inputs::GetNoteInput;
use crate::mcp::inputs::GetRolloverInput;
use crate::mcp::inputs::ListDecksInput;
use crate::mcp::inputs::PackageInput;
use crate::mcp::inputs::RemoveDeckInput;
use crate::mcp::inputs::RenameDeckInput;
use crate::mcp::inputs::SetDeckConfigInput;
use crate::mcp::inputs::SetRolloverInput;
use crate::mcp::inputs::StatsInput;
use crate::mcp::inputs::UpdateNoteInput;
use crate::mcp::inputs::page_items;
use crate::mcp::inputs::validate_card_ids;
use crate::mcp::inputs::validate_deck_name;
use crate::mcp::inputs::validate_due_offset;
use crate::mcp::inputs::validate_fields;
use crate::mcp::inputs::validate_limit;
use crate::mcp::inputs::validate_path;
use crate::mcp::inputs::validate_query;

#[test]
fn input_schemas_close_unknown_fields() {
    for schema in [
        schema_for!(ListDecksInput),
        schema_for!(DueCardsInput),
        schema_for!(FindCardsInput),
        schema_for!(GetCardsInput),
        schema_for!(GetNoteInput),
        schema_for!(AddNoteInput),
        schema_for!(UpdateNoteInput),
        schema_for!(CreateDeckInput),
        schema_for!(RenameDeckInput),
        schema_for!(RemoveDeckInput),
        schema_for!(GetDeckConfigInput),
        schema_for!(SetDeckConfigInput),
        schema_for!(GetRolloverInput),
        schema_for!(SetRolloverInput),
        schema_for!(AnswerCardInput),
        schema_for!(StatsInput),
        schema_for!(PackageInput),
    ] {
        let value = serde_json::to_value(schema).unwrap();
        assert_eq!(value["additionalProperties"], json!(false));
        assert_eq!(value["type"], json!("object"));
        assert_schema_descriptions(&value);
    }
}

#[test]
fn write_tools_require_const_true() {
    for schema in [
        schema_for!(AddNoteInput),
        schema_for!(UpdateNoteInput),
        schema_for!(CreateDeckInput),
        schema_for!(RenameDeckInput),
        schema_for!(RemoveDeckInput),
        schema_for!(SetDeckConfigInput),
        schema_for!(SetRolloverInput),
        schema_for!(AnswerCardInput),
        schema_for!(PackageInput),
    ] {
        let value = serde_json::to_value(schema).unwrap();
        assert_eq!(value["properties"]["confirm"]["const"], json!(true));
        assert!(
            value["required"]
                .as_array()
                .unwrap()
                .contains(&json!("confirm"))
        );
    }
}

#[test]
fn query_limit_offset_and_page_schemas_match_the_design() {
    let value = serde_json::to_value(schema_for!(FindCardsInput)).unwrap();
    assert_eq!(value["properties"]["query"]["minLength"], json!(1));
    assert_eq!(value["properties"]["limit"]["minimum"], json!(1));
    assert_eq!(value["properties"]["limit"]["maximum"], json!(200));
    assert_eq!(value["properties"]["limit"]["default"], json!(20));

    let value = serde_json::to_value(schema_for!(DueCardsInput)).unwrap();
    assert_eq!(value["properties"]["limit"]["default"], json!(20));
    assert_eq!(value["properties"]["include_notes"]["default"], json!(true));
    assert_eq!(value["properties"]["offset"]["maximum"], json!(100_000));

    let value = serde_json::to_value(schema_for!(AnswerCardInput)).unwrap();
    assert_eq!(
        value["properties"]["elapsed_ms"]["maximum"],
        json!(4_294_967_295_u64)
    );

    let value = serde_json::to_value(schema_for!(GetCardsInput)).unwrap();
    assert_eq!(value["properties"]["card_ids"]["maxItems"], json!(200));

    let value = serde_json::to_value(schema_for!(PackageInput)).unwrap();
    assert_eq!(value["properties"]["path"]["minLength"], json!(1));

    let value = serde_json::to_value(schema_for!(AddNoteInput)).unwrap();
    assert!(
        serde_json::to_string(&value)
            .unwrap()
            .contains("collection")
    );
}

#[test]
fn limit_offset_card_ids_and_fields_validate_bounds() {
    assert_eq!(validate_limit(20).unwrap(), 20);
    assert!(validate_limit(0).is_err());
    assert!(validate_limit(201).is_err());
    assert_eq!(validate_due_offset(0).unwrap(), 0);
    assert!(validate_due_offset(100_001).is_err());
    assert_eq!(page_items(vec![1, 2, 3], 2, 2), (vec![3], None, false));
    assert_eq!(page_items(vec![1, 2, 3], 0, 2), (vec![1, 2], Some(2), true));
    assert!(validate_card_ids(&[1]).is_ok());
    assert!(validate_card_ids(&[]).is_err());
    assert!(validate_card_ids(&vec![1; 201]).is_err());
    assert!(validate_fields(&[String::from("Front")]).is_ok());
    assert!(validate_fields(&[String::new()]).is_err());
    assert!(validate_fields(&[String::from("Front"), String::new()]).is_ok());
}

#[test]
fn query_and_path_validation_reject_unsafe_values() {
    assert!(validate_query("deck:Default").is_ok());
    assert!(validate_query("  ").is_err());
    assert_eq!(
        validate_path("backup.apkg").unwrap(),
        PathBuf::from("backup.apkg")
    );
    assert!(validate_path("../other.apkg").is_err());
    assert!(validate_path("/tmp/other.apkg").is_err());
    assert!(validate_path("").is_err());
    assert!(validate_path(".").is_err());
}

#[test]
fn unknown_fields_fail_deserialization() {
    let result = serde_json::from_value::<AddNoteInput>(json!({
        "model_id": 1, "deck_id": 1, "fields": ["a"], "confirm": true, "extra": 1,
    }));
    assert!(result.is_err());
}

#[test]
fn false_confirmation_deserializes_but_is_rejected_by_the_tool() {
    let parsed: AddNoteInput = serde_json::from_value(json!({
        "model_id": 1, "deck_id": 1, "fields": ["a"], "confirm": false,
    }))
    .unwrap();
    assert!(!parsed.confirm);
}

#[test]
fn rating_enum_is_lowercase() {
    let parsed: AnswerCardInput = serde_json::from_value(json!({
        "card_id": 1, "rating": "good", "confirm": true,
    }))
    .unwrap();
    assert_eq!(serde_json::to_value(parsed.rating).unwrap(), json!("good"));
    assert!(
        serde_json::from_value::<AnswerCardInput>(json!({
            "card_id": 1, "rating": "very-good", "confirm": true,
        }))
        .is_err()
    );
}

#[test]
fn deck_name_validation_rejects_blank_and_broken_hierarchies() {
    assert_eq!(validate_deck_name(" A::B ").unwrap(), "A::B");
    assert!(validate_deck_name("").is_err());
    assert!(validate_deck_name("A::").is_err());
    assert!(validate_deck_name("::B").is_err());
}
