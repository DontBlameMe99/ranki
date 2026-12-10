//! JSON-RPC envelopes, error mapping, and request parsing.

use std::fmt;

use ranki_math::FieldError;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::CliError;
use crate::error::ErrorCode;
use crate::error::InterfaceError;

pub const API_VERSION: u32 = 6;
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct RpcError(InterfaceError);

impl From<InterfaceError> for RpcError {
    fn from(error: InterfaceError) -> Self {
        Self(error)
    }
}

impl From<ranki_model::StoreError> for RpcError {
    fn from(error: ranki_model::StoreError) -> Self {
        Self(error.into())
    }
}

impl From<CliError> for RpcError {
    fn from(error: CliError) -> Self {
        Self(error.into())
    }
}

impl From<String> for RpcError {
    fn from(error: String) -> Self {
        Self(InterfaceError::message(error))
    }
}

impl From<&str> for RpcError {
    fn from(error: &str) -> Self {
        Self(InterfaceError::message(error))
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl From<RpcError> for InterfaceError {
    fn from(error: RpcError) -> Self {
        error.0
    }
}

#[derive(Debug, Deserialize)]
pub struct RpcRequest {
    pub action: String,
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default)]
    pub params: Option<Value>,
}

#[derive(Debug, Serialize)]
pub struct RpcResponse {
    pub result: Value,
    pub error: Option<String>,
    #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
    pub error_code: Option<&'static str>,
}

impl RpcResponse {
    pub const fn ok(result: Value) -> Self {
        Self {
            result,
            error: None,
            error_code: None,
        }
    }

    pub fn error(source: impl Into<InterfaceError>) -> Self {
        let mapped = source.into();
        let code = mapped.code();
        let (_, message) = mapped.into_parts();
        Self {
            result: Value::Null,
            error: Some(message),
            error_code: Some(code.as_str()),
        }
    }
}

pub fn math_rpc_error(errors: &[FieldError]) -> RpcError {
    let messages = errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    InterfaceError::new(
        ErrorCode::InvalidData,
        format!("invalid math: {messages}"),
    )
    .into()
}

pub fn parse_request(body: &[u8]) -> Result<RpcRequest, RpcResponse> {
    let request: RpcRequest =
        serde_json::from_slice(body).map_err(|error| {
            RpcResponse::error(format!("invalid JSON: {error}"))
        })?;
    if request.version.is_some_and(|version| version > API_VERSION) {
        return Err(RpcResponse::error(format!(
            "unsupported protocol version: {}",
            request.version.unwrap_or_default()
        )));
    }
    Ok(request)
}
