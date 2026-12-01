#![expect(
    clippy::redundant_pub_crate,
    reason = "helpers are shared only with the crate root"
)]
//! `AnkiWeb` sync wiring for the command line binary.
//!
//! Credentials come from the environment or a private host-key file. They are
//! never stored in config, printed, or included in a `Debug` implementation.

mod automatic;
mod command;
mod credentials;
mod transport;

#[cfg(test)]
mod fixtures;

pub(super) use automatic::after_quit;
pub(super) use automatic::sync_once;
pub(super) use automatic::warn_outcome;
pub(super) use command::SyncMode;
pub(super) use command::manual_sync;
pub(super) use credentials::SyncAuth;
#[cfg(feature = "desktop")]
pub(super) use credentials::hand_key_to_window;
pub(super) use credentials::startup_credentials;
pub(super) use transport::TransportRef;
pub(super) use transport::lazy_http_transport;
