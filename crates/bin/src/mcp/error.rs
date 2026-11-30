//! Tool failures mapped to JSON-RPC protocol errors and tool-call results.

use std::borrow::Cow;

use rmcp::ErrorData;
use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::CallToolResponse;
use rmcp::model::CallToolResult;
use rmcp::model::ContentBlock;
use serde_json::json;

use crate::CliError;
use crate::error::ErrorCode;
use crate::error::InterfaceError;

/// Protocol errors stay protocol errors; operational failures become tool errors.
pub(super) enum ToolError {
    Protocol(ErrorData),
    Call(InterfaceError),
}

impl ToolError {
    pub(super) fn call(message: impl Into<String>) -> Self {
        Self::Call(InterfaceError::message(message))
    }
}

impl From<ErrorData> for ToolError {
    fn from(error: ErrorData) -> Self {
        Self::Protocol(error)
    }
}

impl From<ranki_model::StoreError> for ToolError {
    fn from(error: ranki_model::StoreError) -> Self {
        Self::Call(error.into())
    }
}

impl From<CliError> for ToolError {
    fn from(error: CliError) -> Self {
        Self::Call(error.into())
    }
}

impl From<ranki_format::FormatError> for ToolError {
    fn from(error: ranki_format::FormatError) -> Self {
        Self::Call(error.into())
    }
}

impl IntoCallToolResult for ToolError {
    fn into_call_tool_result(self) -> Result<CallToolResponse, ErrorData> {
        match self {
            Self::Protocol(error) => Err(error),
            Self::Call(error) => {
                let (code, message) = error.into_parts();
                let text = tool_message(code, message);
                Ok(CallToolResult::error(vec![ContentBlock::text(text)]).into())
            }
        }
    }
}

fn tool_message(code: ErrorCode, message: String) -> String {
    if code == ErrorCode::Message {
        message
    } else {
        format!("[{}] {message}", code.as_str())
    }
}

pub(super) fn math_tool_error(errors: &[ranki_math::FieldError]) -> ToolError {
    let value = json!({
        "error": "invalid math",
        "fields": errors
            .iter()
            .map(|error| json!({"field": error.field, "message": &error.message}))
            .collect::<Vec<_>>()
    });
    ToolError::Call(InterfaceError::new(
        ErrorCode::InvalidData,
        value.to_string(),
    ))
}

pub(super) fn invalid(message: impl Into<String>) -> ErrorData {
    ErrorData::invalid_params(Cow::Owned(message.into()), None)
}
