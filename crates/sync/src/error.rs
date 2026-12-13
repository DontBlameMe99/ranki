use std::io;
use std::result;
use thiserror::Error;

pub type Result<T> = result::Result<T, SyncError>;

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SyncError {
    #[error("no sync credentials are available")]
    NoCredentials,

    #[error("sync authentication failed")]
    Auth,

    #[error("server rejected the collection: {0}")]
    DatabaseCheck(String),

    #[error("sync conflict: {0}")]
    Conflict(String),

    #[error("client is too old for this server")]
    ClientTooOld,

    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },

    #[error("server message: {0}")]
    ServerMessage(String),

    #[error("clock skew exceeds 300 seconds")]
    ClockSkew,

    #[error("too many sync redirects")]
    TooManyRedirects,

    #[error("no network connection")]
    Offline,

    #[error("network error: {0}")]
    Network(String),

    #[error("sync cancelled")]
    Cancelled,

    #[error("sync request timed out")]
    Timeout,

    #[error("sync payload is too large")]
    TooLarge,

    #[error("invalid sync response: {0}")]
    Decode(String),

    #[error("collection database error: {0}")]
    Database(String),

    #[error("file error: {0}")]
    Io(String),

    #[error("sync state error: {0}")]
    State(String),
}

impl SyncError {
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Network(_)
                | Self::Timeout
                | Self::Server {
                    status: 500..=599,
                    ..
                }
        )
    }
}

impl From<io::Error> for SyncError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<serde_json::Error> for SyncError {
    fn from(error: serde_json::Error) -> Self {
        Self::Decode(error.to_string())
    }
}

impl From<rusqlite::Error> for SyncError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}
