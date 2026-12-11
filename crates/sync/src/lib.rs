//! Minimal `AnkiWeb` v11 sync for Ranki.
//!
//! [`SyncClient`] implements login, metadata checks, full upload, full download,
//! and a conservative automatic [`SyncClient::sync`]. A sync where both copies
//! changed is merged: the rows the side that kept the shared structure
//! changed since the last sync are replayed onto the side that moved,
//! whose structure and deletions stand. A row both copies changed keeps
//! the later modification time, and a deletion on either side wins over
//! an edit of the same row. The client asks when both sides changed the
//! structure, when no shared stamp exists and both collections hold
//! cards, or when a replayed note's field layout cannot be mapped onto
//! the base layout. Two populated copies with no recorded stamps settle
//! without asking when their modification, structure, and USN stamps all
//! match.
//! library never holds up the collection. [`SyncClient::sync_with_media_usn`]
//! returns the media USN seen by the collection sync, which callers can pass to
//! [`SyncClient::sync_media_with_usn`] without a second media begin request.
//! Media syncs checkpoint their manifest cursor, so a later run resumes after
//! the last completed group. A file added, changed, or deleted on either copy
//! reaches the other: the change log lives in Anki's own
//! `collection.media.db2` beside the media folder.
//!
//! HTTP lives behind the object-safe [`SyncTransport`] trait. [`HttpTransport`]
//! uses a blocking client, sends the `anki-sync` header fields `v`, `k`, `c`,
//! and `s`, disables redirects, and applies bounded timeouts and retries.
//! [`MockTransport`] provides scripted responses and failures for tests.
//!
//! Requests and responses are raw zstd-framed bytes. The client owns framing,
//! decompression, status checks, and payload limits. The caller supplies a state
//! file inside Ranki's app data directory. It stores only the host key and sync
//! metadata, with mode `0600` on Unix. Credentials are passed to [`SyncClient::login`] or
//! [`SyncClient::sync`] and are never written to disk or diagnostics.
//!
//! Callers choose [`SyncClient::full_upload`] or [`SyncClient::full_download`]
//! explicitly when [`SyncOutcome::Conflict`] is returned. A caller that writes
//! the collection on one thread builds the client with
//! [`SyncClient::stage_install`], which leaves a download or merge as a
//! [`StagedCollection`] to install on that thread.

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
    DEFAULT_ENDPOINT, HttpTransport, ORIGINAL_SIZE_HEADER, RetryPolicy,
    SYNC_PLATFORM, SyncMethod, SyncResponse, SyncTransport, TransportConfig,
};

#[cfg(test)]
mod tests;
