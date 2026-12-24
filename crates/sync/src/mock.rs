use crate::error::{Result, SyncError};
use crate::transport::{
    DEFAULT_ENDPOINT, RetryPolicy, SyncMethod, SyncTransport,
    normalize_endpoint,
};
use crate::wire::{self, ORIGINAL_SIZE_HEADER, SyncResponse};
use http::HeaderMap;
use http::HeaderValue;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedRequest {
    pub method: SyncMethod,
    pub body: Vec<u8>,
    pub endpoint: String,
    pub host_key: String,
}

pub type MockResponse = SyncResponse;

impl SyncResponse {
    pub fn ok_json<T: Serialize>(value: &T) -> Result<Self> {
        let json = serde_json::to_vec(value)?;
        Self::ok_bytes(json)
    }

    pub fn ok_bytes(raw: impl Into<Vec<u8>>) -> Result<Self> {
        let bytes = raw.into();
        let body = wire::frame(&bytes)?;
        let mut headers = HeaderMap::new();
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_string();
        if let Ok(value) = HeaderValue::try_from(size) {
            headers.insert(ORIGINAL_SIZE_HEADER, value);
        }
        Ok(Self {
            status: 200,
            headers,
            body,
        })
    }

    #[must_use]
    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            headers: HeaderMap::new(),
            body: message.into().into_bytes(),
        }
    }

    #[must_use]
    pub const fn raw(status: u16, body: Vec<u8>, headers: HeaderMap) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MockTransport {
    responses: BTreeMap<SyncMethod, VecDeque<MockResponse>>,
    failures: BTreeMap<SyncMethod, VecDeque<SyncError>>,
    requests: Vec<RecordedRequest>,
    endpoint: String,
    host_key: String,
    retry_policy: RetryPolicy,
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl MockTransport {
    #[must_use]
    pub fn new() -> Self {
        Self {
            responses: BTreeMap::new(),
            failures: BTreeMap::new(),
            requests: Vec::new(),
            endpoint: DEFAULT_ENDPOINT.to_owned(),
            host_key: String::new(),
            retry_policy: RetryPolicy {
                retries: 0,
                backoff: Duration::ZERO,
            },
        }
    }

    #[must_use]
    pub fn with_response(
        mut self,
        method: SyncMethod,
        response: MockResponse,
    ) -> Self {
        self.responses
            .entry(method)
            .or_default()
            .push_back(response);
        self
    }

    #[must_use]
    pub fn with_failure(
        mut self,
        method: SyncMethod,
        error: SyncError,
    ) -> Self {
        self.failures.entry(method).or_default().push_back(error);
        self
    }

    #[must_use]
    pub fn requests(&self) -> &[RecordedRequest] {
        &self.requests
    }

    #[must_use]
    pub const fn request_count(&self) -> usize {
        self.requests.len()
    }
}

impl SyncTransport for MockTransport {
    fn call(
        &mut self,
        method: SyncMethod,
        body: &[u8],
    ) -> Result<SyncResponse> {
        self.requests.push(RecordedRequest {
            method,
            body: body.to_vec(),
            endpoint: self.endpoint.clone(),
            host_key: self.host_key.clone(),
        });
        if let Some(error) =
            self.failures.get_mut(&method).and_then(VecDeque::pop_front)
        {
            return Err(error);
        }
        self.responses
            .get_mut(&method)
            .and_then(VecDeque::pop_front)
            .ok_or_else(|| {
                SyncError::Network("no scripted response".to_owned())
            })
    }
    fn set_endpoint(&mut self, endpoint: &str) -> Result<()> {
        self.endpoint = normalize_endpoint(endpoint)?;
        Ok(())
    }

    fn set_host_key(&mut self, key: &str) {
        key.clone_into(&mut self.host_key);
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.retry_policy
    }
}
