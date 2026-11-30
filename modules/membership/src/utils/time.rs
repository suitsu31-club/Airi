//! Timestamps as the `membership` tables store them: UTC, without an offset.

use std::time::SystemTime;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn round_trips_through_unix_ms() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_764_000_000_123);
        assert_eq!(utc(at).map(unix_ms), Some(1_764_000_000_123));
        let before = SystemTime::UNIX_EPOCH - Duration::from_millis(1_500);
        assert_eq!(utc(before).map(unix_ms), Some(-1_500));
    }
}
