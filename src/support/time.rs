//! Time conversions between the framework's `jiff::Timestamp` and `chrono::DateTime`.
//!
//! The framework stores `Timestamp` because jiff is its date library; the S3 surface formats
//! `chrono` values because `chrono` has the RFC 7231 formatting the XML bodies need. This
//! module is the single bridge, so neither side has to know about the other's type.

use chrono::{DateTime, TimeZone, Utc};
use laravel::time::Timestamp;

/// Converts a stored timestamp to UTC.
pub fn to_utc(timestamp: Timestamp) -> DateTime<Utc> {
    Utc.timestamp_opt(timestamp.as_second(), 0)
        .single()
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).expect("the Unix epoch is a valid instant"))
}

/// Converts an optional stored timestamp, falling back to now.
pub fn to_utc_or_now(timestamp: Option<Timestamp>) -> DateTime<Utc> {
    timestamp.map(to_utc).unwrap_or_else(Utc::now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_instant_round_trips() {
        // 2026-01-01T00:00:00Z
        let stamp: Timestamp = "2026-01-01T00:00:00Z".parse().expect("a valid timestamp");
        let converted = to_utc(stamp);
        assert_eq!(converted.timestamp(), 1_767_225_600);
    }

    #[test]
    fn missing_becomes_now() {
        let before = Utc::now().timestamp();
        let converted = to_utc_or_now(None);
        assert!(converted.timestamp() >= before);
    }
}
