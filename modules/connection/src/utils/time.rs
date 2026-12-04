//! Timestamps as the `connection` tables store them (UTC, without an
//! offset), and as the caches store them (Unix milliseconds).

use std::time::{Duration, SystemTime};
use time::{OffsetDateTime, PrimitiveDateTime};

/// `at` in UTC; `None` outside the dates `time` represents.
pub fn utc(at: SystemTime) -> Option<PrimitiveDateTime> {
    let at = match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => OffsetDateTime::UNIX_EPOCH.checked_add(after.try_into().ok()?)?,
        Err(before) => {
            OffsetDateTime::UNIX_EPOCH.checked_sub(before.duration().try_into().ok()?)?
        }
    };
    Some(PrimitiveDateTime::new(at.date(), at.time()))
}

/// Unix milliseconds of the UTC time `at`.
pub fn unix_ms(at: PrimitiveDateTime) -> i64 {
    let at = at.assume_utc();
    at.unix_timestamp()
        .saturating_mul(1000)
        .saturating_add(i64::from(at.millisecond()))
}

/// Unix milliseconds of `at`; `0` before the epoch.
pub fn instant_unix_ms(at: SystemTime) -> i64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// The instant `ms` Unix milliseconds name; `None` if negative.
pub fn from_unix_ms(ms: i64) -> Option<SystemTime> {
    let ms = u64::try_from(ms).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms))
}

/// The UTC time `at` as an instant.
pub fn instant(at: PrimitiveDateTime) -> SystemTime {
    at.assume_utc().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_unix_ms() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_764_000_000_123);
        let utc_at = utc(at).unwrap();
        assert_eq!(unix_ms(utc_at), 1_764_000_000_123);
        assert_eq!(from_unix_ms(unix_ms(utc_at)), Some(at));
        assert_eq!(instant(utc_at), at);
        assert_eq!(from_unix_ms(-1), None);
    }
}
