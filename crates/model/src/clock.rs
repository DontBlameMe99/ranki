use std::error::Error;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::time::{Duration, SystemTime, SystemTimeError, UNIX_EPOCH};

#[derive(Debug)]
pub enum ClockError {
    BeforeEpoch(SystemTimeError),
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

pub fn unix_duration() -> Result<Duration, SystemTimeError> {
    SystemTime::now().duration_since(UNIX_EPOCH)
}

pub fn now_secs() -> Result<i64, ClockError> {
    let seconds = unix_duration().map_err(ClockError::BeforeEpoch)?.as_secs();
    i64::try_from(seconds).map_err(|_| ClockError::OutOfRange)
}

pub fn now_ms() -> Result<i64, ClockError> {
    let millis = unix_duration()
        .map_err(ClockError::BeforeEpoch)?
        .as_millis();
    i64::try_from(millis).map_err(|_| ClockError::OutOfRange)
}
