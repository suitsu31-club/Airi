//! Conversions between wire values every module's `rpc` handlers share and
//! domain values. Every malformed value is [`Error::InvalidInput`].

use crate::Error;
use prost_types::Timestamp;
use time::{OffsetDateTime, PrimitiveDateTime};
use uuid::Uuid;

/// A UUID string.
pub fn uuid(text: &str) -> Result<Uuid, Error> {
    Uuid::parse_str(text).map_err(|_| Error::InvalidInput)
}

/// A UTC timestamp as the wire carries it.
pub fn timestamp(at: PrimitiveDateTime) -> Timestamp {
    let at = at.assume_utc();
    Timestamp {
        seconds: at.unix_timestamp(),
        // At most 999_999_999, which fits.
        nanos: i32::try_from(at.nanosecond()).unwrap_or(i32::MAX),
    }
}

/// A wire timestamp as a UTC `PrimitiveDateTime`.
pub fn primitive(at: &Timestamp) -> Result<PrimitiveDateTime, Error> {
    let nanos = i128::from(at.seconds)
        .checked_mul(1_000_000_000)
        .and_then(|nanos| nanos.checked_add(i128::from(at.nanos)))
        .ok_or(Error::InvalidInput)?;
    let at = OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(|_| Error::InvalidInput)?;
    Ok(PrimitiveDateTime::new(at.date(), at.time()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_round_trip() {
        let at = OffsetDateTime::from_unix_timestamp_nanos(1_764_506_096_789_000_000).unwrap();
        let at = PrimitiveDateTime::new(at.date(), at.time());
        assert_eq!(primitive(&timestamp(at)).unwrap(), at);
    }
}
