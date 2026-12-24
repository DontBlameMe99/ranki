mod automatic;
mod command;
mod credentials;
mod transport;

#[cfg(test)]
mod fixtures;

pub use automatic::SyncAttempt;
pub use automatic::after_quit;
pub use automatic::sync_once;
pub use command::ManualSync;
pub use command::SyncMode;
pub use credentials::SyncAuth;
#[cfg(feature = "desktop")]
pub use credentials::hand_key_to_window;
pub use credentials::startup_credentials;
pub use transport::TransportRef;
pub use transport::lazy_http_transport;
