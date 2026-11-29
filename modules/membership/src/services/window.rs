//! Validity windows of memberships and grants.

use crate::utils::time::unix_ms;
use base::Error;
use time::PrimitiveDateTime;

/// When a membership or a grant counts: from `from` (inclusive) until
/// `until` (exclusive), both UTC; `None` leaves that side open. The default
/// is open on both sides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub from: Option<PrimitiveDateTime>,
    pub until: Option<PrimitiveDateTime>,
}

impl Window {
    /// A window a caller may set at `now`: `from` before `until` when both
    /// are set, and `until` after `now`. `InvalidInput` otherwise.
    pub fn validate(&self, now: PrimitiveDateTime) -> Result<(), Error> {
        let ordered = match (self.from, self.until) {
            (Some(from), Some(until)) => from < until,
            _ => true,
        };
        let open = self.until.is_none_or(|until| until > now);
        if ordered && open {
            Ok(())
        } else {
            Err(Error::InvalidInput)
        }
    }

    /// `from` in Unix milliseconds, for events.
    pub fn from_ms(&self) -> Option<i64> {
        self.from.map(unix_ms)
    }

    /// `until` in Unix milliseconds, for events.
    pub fn until_ms(&self) -> Option<i64> {
        self.until.map(unix_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Date, Month, Time};

    fn day(month: Month, day: u8) -> PrimitiveDateTime {
        PrimitiveDateTime::new(
            Date::from_calendar_date(2026, month, day).unwrap(),
            Time::MIDNIGHT,
        )
    }

    #[test]
    fn accepts_open_and_ordered_windows() {
        let now = day(Month::January, 10);
        assert!(Window::default().validate(now).is_ok());
        let past_start = Window {
            from: Some(day(Month::January, 1)),
            until: None,
        };
        assert!(past_start.validate(now).is_ok());
        let ordered = Window {
            from: Some(day(Month::February, 1)),
            until: Some(day(Month::March, 1)),
        };
        assert!(ordered.validate(now).is_ok());
    }

    #[test]
    fn rejects_reversed_or_ended_windows() {
        let now = day(Month::January, 10);
        let reversed = Window {
            from: Some(day(Month::March, 1)),
            until: Some(day(Month::February, 1)),
        };
        assert!(matches!(reversed.validate(now), Err(Error::InvalidInput)));
        let empty = Window {
            from: Some(day(Month::March, 1)),
            until: Some(day(Month::March, 1)),
        };
        assert!(matches!(empty.validate(now), Err(Error::InvalidInput)));
        let ended = Window {
            from: None,
            until: Some(now),
        };
        assert!(matches!(ended.validate(now), Err(Error::InvalidInput)));
    }
}
