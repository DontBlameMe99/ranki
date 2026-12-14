//! Minimal `AnkiWeb` v11 sync. Requests and responses are raw zstd-framed bytes.
//! Both-changed syncs merge by replaying one side's changed rows onto the other:
//! deletion wins over edit, and the later modification wins otherwise.
//! Credentials are never persisted. The state file holds only the host key and sync
//! metadata, mode 0600 on Unix.

mod client;
mod error;
mod media;
mod media_db;
mod merge;
mod mock;
mod state;
mod transport;
mod wire;

pub use client::{
    Credentials, MediaProgress, MediaProgressFn, RemoteStatus,
    StagedCollection, SyncClient, SyncOutcome, SyncedCollection,
};
pub use error::{Result, SyncError};
pub use media::safe_media_name;
pub use mock::{MockResponse, MockTransport, RecordedRequest};
pub use state::{SyncState, clear_host_key, set_endpoint, set_host_key};
pub use transport::{
    DEFAULT_ENDPOINT, HttpTransport, RetryPolicy, SyncMethod, SyncResponse,
    SyncTransport, TransportConfig,
};

#[cfg(test)]
mod tests;
