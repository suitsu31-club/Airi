//! Timestamps as the `notification` tables store them (UTC, without an
//! offset), and as notices show them.

use std::time::SystemTime;
use time::{Duration, OffsetDateTime, PrimitiveDateTime, UtcOffset};

/// `secs` seconds before `at`, in UTC; `None` before the earliest date
/// `time` represents.
pub fn utc_secs_before(at: SystemTime, secs: u32) -> Option<PrimitiveDateTime> {
    let at = OffsetDateTime::from(at).to_offset(UtcOffset::UTC);
    PrimitiveDateTime::new(at.date(), at.time()).checked_sub(Duration::seconds(i64::from(secs)))
}

/// The UTC minute at or after `unix_ms` Unix milliseconds, as
/// `YYYY-MM-DD HH:MM UTC`: a notice that says "until" must not name a
/// moment that is too early. `None` outside the dates `time` represents.
pub fn utc_minute(unix_ms: i64) -> Option<String> {
    minute(unix_ms.saturating_add(59_999).div_euclid(60_000))
}

/// The UTC minute at or before `unix_ms` Unix milliseconds, as
/// `YYYY-MM-DD HH:MM UTC`: a notice that names a deadline must not name a
/// moment after it. `None` outside the dates `time` represents.
pub fn utc_minute_before(unix_ms: i64) -> Option<String> {
    minute(unix_ms.div_euclid(60_000))
}

/// The minute `minutes` after the Unix epoch, as `YYYY-MM-DD HH:MM UTC`.
fn minute(minutes: i64) -> Option<String> {
    let at = OffsetDateTime::from_unix_timestamp(minutes.checked_mul(60)?).ok()?;
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02} UTC",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_shown_as_the_utc_minute_at_or_after_it() {
        // 2026-12-03 10:15:00 UTC.
        let minute = 1_796_292_900_000;
        assert_eq!(utc_minute(minute).unwrap(), "2026-12-03 10:15 UTC");
        assert_eq!(utc_minute(minute + 1).unwrap(), "2026-12-03 10:16 UTC");
        assert_eq!(utc_minute(minute - 1).unwrap(), "2026-12-03 10:15 UTC");
        assert_eq!(utc_minute(i64::MAX), None);
    }

    #[test]
    fn a_deadline_is_shown_as_the_utc_minute_at_or_before_it() {
        // 2026-12-03 10:15:00 UTC.
        let minute = 1_796_292_900_000;
        assert_eq!(utc_minute_before(minute).unwrap(), "2026-12-03 10:15 UTC");
        assert_eq!(
            utc_minute_before(minute + 59_999).unwrap(),
            "2026-12-03 10:15 UTC"
        );
        assert_eq!(
            utc_minute_before(minute - 1).unwrap(),
            "2026-12-03 10:14 UTC"
        );
        assert_eq!(utc_minute_before(i64::MIN), None);
    }
}
