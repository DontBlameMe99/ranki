//! Clock, id and guid generation in Anki's units.

use ranki_model::Id;
use ranki_model::StoreError;
use std::process;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

static GUID_SEQUENCE: AtomicU64 = AtomicU64::new(0);

const BASE91: &[u8; 91] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&()*+,-./:;<=>?@[]^_`{|}~";

pub fn now_secs() -> Result<i64, StoreError> {
    let millis = now_ms()?;
    millis
        .checked_div(1000)
        .ok_or_else(|| StoreError::Backend("invalid clock".into()))
}

pub fn now_ms() -> Result<i64, StoreError> {
    let duration =
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| {
                StoreError::Backend(format!("system clock: {error}"))
            })?;
    i64::try_from(duration.as_millis())
        .map_err(|_| StoreError::Backend("clock overflow".into()))
}

/// Minutes west of UTC in the local timezone, including daylight saving time.
///
/// # Errors
/// Returns an error when the timestamp cannot be represented.
pub fn local_minutes_west(now_secs: i64) -> Result<i32, StoreError> {
    let stamp =
        chrono::DateTime::from_timestamp(now_secs, 0).ok_or_else(|| {
            StoreError::InvalidData(format!("invalid timestamp: {now_secs}"))
        })?;
    Ok(stamp
        .with_timezone(&chrono::Local)
        .offset()
        .utc_minus_local()
        .div_euclid(60))
}

/// Local calendar day number: days since 1970-01-01 in the local time zone.
///
/// # Errors
/// Returns an error when the timestamp cannot be represented.
pub fn local_day(now_secs: i64) -> Result<i64, StoreError> {
    let stamp =
        chrono::DateTime::from_timestamp(now_secs, 0).ok_or_else(|| {
            StoreError::InvalidData(format!("invalid timestamp: {now_secs}"))
        })?;
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
        .ok_or_else(|| StoreError::Backend("invalid epoch".into()))?;
    Ok(stamp
        .with_timezone(&chrono::Local)
        .date_naive()
        .signed_duration_since(epoch)
        .num_days())
}

pub fn next_id() -> Result<Id, StoreError> {
    Ok(ranki_model::next_id(now_ms()?))
}

pub fn guid(id: Id) -> Result<String, StoreError> {
    let duration =
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| {
                StoreError::Backend(format!("system clock: {error}"))
            })?;
    let nanos = duration
        .as_secs()
        .wrapping_mul(1_000_000_000)
        .wrapping_add(u64::from(duration.subsec_nanos()));
    let seed = nanos
        ^ u64::from(process::id()).rotate_left(32)
        ^ u64::try_from(id).unwrap_or_default().rotate_left(17)
        ^ GUID_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(anki_base91(seed))
}

fn anki_base91(mut value: u64) -> String {
    let mut reversed = String::new();
    while value > 0 {
        let digit = usize::try_from(value % 91).unwrap_or(0);
        reversed.push(char::from(BASE91.get(digit).copied().unwrap_or(b'?')));
        value /= 91;
    }
    reversed.chars().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::anki_base91;

    #[test]
    fn base91_matches_anki_vectors() {
        assert_eq!(anki_base91(0), "");
        assert_eq!(anki_base91(1), "b");
        assert_eq!(anki_base91(1_234_567_890), "saAKk");
        assert_eq!(anki_base91(u64::MAX), "Rj&Z5m[>Zp");
    }
}
