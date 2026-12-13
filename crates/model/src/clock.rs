//! Reading the system clock as Unix timestamps.

use std::error::Error;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::time::{Duration, SystemTime, SystemTimeError, UNIX_EPOCH};

/// Why the system clock could not be read as a Unix timestamp.
#[derive(Debug)]
pub enum ClockError {
    /// The system clock sits before the Unix epoch.
    BeforeEpoch(SystemTimeError),
    /// The Unix timestamp does not fit in an `i64`.
    OutOfRange,
}

impl Display for ClockError {
    fn fmt(&self, formatter: &mut Formatter) -> FmtResult {
        match self {
            Self::BeforeEpoch(error) => write!(formatter, "{error}"),
            Self::OutOfRange => formatter.write_str("clock out of range"),
        }
    }
}

impl Error for ClockError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::BeforeEpoch(error) => Some(error),
            Self::OutOfRange => None,
        }
    }
}

/// Elapsed time since the Unix epoch, as the system clock reads it.
///
/// # Errors
///
/// Returns the error when the system clock sits before the Unix epoch.
pub fn unix_duration() -> Result<Duration, SystemTimeError> {
    SystemTime::now().duration_since(UNIX_EPOCH)
}

/// Seconds since the Unix epoch, as the system clock reads it.
///
/// # Errors
///
/// Returns [`ClockError::BeforeEpoch`] when the system clock sits before
/// the Unix epoch, and [`ClockError::OutOfRange`] when the reading does
/// not fit in an `i64`.
pub fn now_secs() -> Result<i64, ClockError> {
    let seconds = unix_duration().map_err(ClockError::BeforeEpoch)?.as_secs();
    i64::try_from(seconds).map_err(|_| ClockError::OutOfRange)
}

/// Milliseconds since the Unix epoch, as the system clock reads it.
///
/// # Errors
///
/// Returns [`ClockError::BeforeEpoch`] when the system clock sits before
/// the Unix epoch, and [`ClockError::OutOfRange`] when the reading does
/// not fit in an `i64`.
pub fn now_ms() -> Result<i64, ClockError> {
    let millis = unix_duration()
        .map_err(ClockError::BeforeEpoch)?
        .as_millis();
    i64::try_from(millis).map_err(|_| ClockError::OutOfRange)
}
