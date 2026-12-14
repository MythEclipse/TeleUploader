//! `Range` request parsing.
//!
//! A range request is the normal way a video player and a resumable download work, so this
//! must accept exactly what the TypeScript parser accepted. Two rules are load-bearing:
//!
//! * A multi-range request (`bytes=0-1,5-6`) is rejected rather than served as the first
//!   range. Serving one range under a multi-range request would hand the client bytes that
//!   do not match the `Content-Range` it asked for.
//! * A suffix range larger than the object (`bytes=-99999` on a 10-byte object) is clamped
//!   to the whole object, which is what RFC 9110 requires and what curl expects.

/// The outcome of parsing a `Range` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSpec {
    /// No usable `Range` header: serve the whole object.
    None,
    /// A satisfiable range, inclusive on both ends.
    Valid { start: u64, end: u64 },
    /// A `Range` header that must be answered with `416`.
    Invalid,
}

impl RangeSpec {
    /// The byte range to serve, defaulting to the whole object.
    pub fn resolve(&self, size: u64) -> (u64, u64) {
        match self {
            Self::Valid { start, end } => (*start, *end),
            _ => (0, size.saturating_sub(1)),
        }
    }
}

/// Whether a string is entirely ASCII digits.
///
/// `u64::from_str` also accepts a leading `+`, which a `Range` header never carries, so the
/// character check comes first.
fn is_decimal(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

/// Parses a `Range` header against an object of `size` bytes.
pub fn parse_range_header(range_header: Option<&str>, size: u64) -> RangeSpec {
    let Some(header) = range_header else {
        return RangeSpec::None;
    };
    if !header.starts_with("bytes=") {
        return RangeSpec::Invalid;
    }

    let spec = header["bytes=".len()..].trim();
    // Multi-range is refused, not approximated.
    if spec.contains(',') {
        return RangeSpec::Invalid;
    }

    let Some(dash) = spec.find('-') else {
        return RangeSpec::Invalid;
    };

    let start_text = spec[..dash].trim();
    let end_text = spec[dash + 1..].trim();

    if start_text.is_empty() && end_text.is_empty() {
        return RangeSpec::Invalid;
    }
    // A zero-length object has no satisfiable range.
    if size == 0 {
        return RangeSpec::Invalid;
    }

    if start_text.is_empty() {
        if !is_decimal(end_text) {
            return RangeSpec::Invalid;
        }
        let Ok(suffix_length) = end_text.parse::<u64>() else {
            return RangeSpec::Invalid;
        };
        if suffix_length == 0 {
            return RangeSpec::Invalid;
        }
        // `bytes=-N` means the last N bytes, clamped to the whole object.
        return RangeSpec::Valid {
            start: size.saturating_sub(suffix_length),
            end: size - 1,
        };
    }

    if !is_decimal(start_text) {
        return RangeSpec::Invalid;
    }
    let Ok(start) = start_text.parse::<u64>() else {
        return RangeSpec::Invalid;
    };
    if start >= size {
        return RangeSpec::Invalid;
    }

    if end_text.is_empty() {
        return RangeSpec::Valid { start, end: size - 1 };
    }
    if !is_decimal(end_text) {
        return RangeSpec::Invalid;
    }
    let Ok(requested_end) = end_text.parse::<u64>() else {
        return RangeSpec::Invalid;
    };
    if requested_end < start {
        return RangeSpec::Invalid;
    }

    RangeSpec::Valid {
        start,
        end: requested_end.min(size - 1),
    }
}

/// The `Content-Range` value for a satisfiable range.
pub fn content_range(start: u64, end: u64, size: u64) -> String {
    format!("bytes {start}-{end}/{size}")
}

/// The `Content-Range` value for an unsatisfiable range.
pub fn unsatisfied_content_range(size: u64) -> String {
    format!("bytes */{size}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_header_is_none() {
        assert_eq!(parse_range_header(None, 100), RangeSpec::None);
    }

    #[test]
    fn a_plain_range_is_exact() {
        assert_eq!(
            parse_range_header(Some("bytes=10-19"), 100),
            RangeSpec::Valid { start: 10, end: 19 }
        );
    }

    #[test]
    fn an_open_ended_range_runs_to_the_last_byte() {
        assert_eq!(
            parse_range_header(Some("bytes=90-"), 100),
            RangeSpec::Valid { start: 90, end: 99 }
        );
    }

    #[test]
    fn a_suffix_range_takes_the_tail() {
        assert_eq!(
            parse_range_header(Some("bytes=-10"), 100),
            RangeSpec::Valid { start: 90, end: 99 }
        );
    }

    #[test]
    fn a_suffix_larger_than_the_object_is_the_whole_object() {
        assert_eq!(
            parse_range_header(Some("bytes=-99999"), 10),
            RangeSpec::Valid { start: 0, end: 9 }
        );
    }

    #[test]
    fn an_end_past_the_object_is_clamped() {
        assert_eq!(
            parse_range_header(Some("bytes=5-99999"), 10),
            RangeSpec::Valid { start: 5, end: 9 }
        );
    }

    #[test]
    fn multi_range_is_refused() {
        assert_eq!(parse_range_header(Some("bytes=0-1,5-6"), 100), RangeSpec::Invalid);
    }

    #[test]
    fn a_start_at_or_past_the_size_is_invalid() {
        assert_eq!(parse_range_header(Some("bytes=100-200"), 100), RangeSpec::Invalid);
        assert_eq!(parse_range_header(Some("bytes=200-300"), 100), RangeSpec::Invalid);
    }

    #[test]
    fn an_inverted_range_is_invalid() {
        assert_eq!(parse_range_header(Some("bytes=20-10"), 100), RangeSpec::Invalid);
    }

    #[test]
    fn non_numeric_and_empty_specs_are_invalid() {
        assert_eq!(parse_range_header(Some("bytes=a-b"), 100), RangeSpec::Invalid);
        assert_eq!(parse_range_header(Some("bytes=-"), 100), RangeSpec::Invalid);
        assert_eq!(parse_range_header(Some("bytes=+1-5"), 100), RangeSpec::Invalid);
        assert_eq!(parse_range_header(Some("items=0-1"), 100), RangeSpec::Invalid);
    }

    #[test]
    fn a_zero_length_object_has_no_range() {
        assert_eq!(parse_range_header(Some("bytes=0-0"), 0), RangeSpec::Invalid);
    }
}
