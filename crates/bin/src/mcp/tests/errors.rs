//! Error mapping between protocol errors and tool results.

use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::CallToolResponse;
use serde_json::json;

use crate::error::ErrorCode;
use crate::mcp::error::ToolError;
use crate::mcp::error::invalid;

#[test]
fn protocol_errors_and_call_errors_stay_distinct() {
    let protocol = ToolError::from(invalid("bad input"));
    assert!(protocol.into_call_tool_result().is_err());

    let call = ToolError::from(crate::CliError::Store(
        ranki_model::StoreError::NotFound(String::from("card")),
    ));
    let response = call.into_call_tool_result().unwrap();
    let CallToolResponse::Complete(result) = response else {
        panic!("call errors must be complete tool responses");
    };
    let response = serde_json::to_value(result).unwrap();
    assert_eq!(response["isError"], json!(true));
    assert!(
        response["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("[not_found]")
    );

    let format = ToolError::from(ranki_format::FormatError::new("bad"));
    let ToolError::Call(mapped) = format else {
        panic!("format failures must be tool errors");
    };
    assert_eq!(mapped.code(), ErrorCode::Format);

    let plain = ToolError::call("plain message");
    let response = plain.into_call_tool_result().unwrap();
    let CallToolResponse::Complete(result) = response else {
        panic!("plain errors must be complete tool responses");
    };
    let response = serde_json::to_value(result).unwrap();
    assert_eq!(response["content"][0]["text"], json!("plain message"));
}
