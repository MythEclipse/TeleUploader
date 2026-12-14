//! Slug derivation for namespaces that must be URL- and S3-safe.
//!
//! Two callers must agree on this rule: the organization slug taken from a user's email
//! local part, and the personal bucket name from the same source. Two copies would be a
//! silent divergence — a user whose organization slugged `a-b` but whose bucket slugged
//! `ab` is a bug nobody notices until an S3 client is handed a name the console never
//! shows.

/// Longest slug produced, leaving room for a uniqueness suffix inside `varchar(63)`.
const MAX_SLUG_LENGTH: usize = 40;
/// The shortest slug the S3 bucket-name rules tolerate.
const MINIMUM_SLUG_LENGTH: usize = 3;
/// Used when the derived fragment is too short to be a legal name.
pub const FALLBACK_SLUG: &str = "user";

/// Derives a lowercase `[a-z0-9-]` fragment from an email's local part.
///
/// Uniqueness is deliberately not solved here: a slug computed from an email cannot be
/// unique on its own (`a.b@x` and `a-b@x` collapse together), so callers append a
/// discriminator and retry.
pub fn slug_fragment(email: &str) -> String {
    let local_part = email.split('@').next().unwrap_or(FALLBACK_SLUG);

    let mut cleaned = String::with_capacity(local_part.len());
    let mut last_was_dash = false;
    for character in local_part.to_lowercase().chars() {
        if character.is_ascii_alphanumeric() {
            cleaned.push(character);
            last_was_dash = false;
        } else if !last_was_dash && !cleaned.is_empty() {
            cleaned.push('-');
            last_was_dash = true;
        }
    }
    while cleaned.ends_with('-') {
        cleaned.pop();
    }

    // An empty slug would produce `--<suffix>`, which reads as a typo, so it falls back.
    if cleaned.len() >= MINIMUM_SLUG_LENGTH {
        cleaned.truncate(MAX_SLUG_LENGTH);
        while cleaned.ends_with('-') {
            cleaned.pop();
        }
        cleaned
    } else {
        FALLBACK_SLUG.to_owned()
    }
}

/// Appends a discriminator to a fragment, for the retry loop when a name is taken.
pub fn slug_with_suffix(fragment: &str, suffix: u32) -> String {
    let candidate = format!("{fragment}-{suffix}");
    if candidate.len() <= MAX_SLUG_LENGTH {
        return candidate;
    }

    let keep = MAX_SLUG_LENGTH.saturating_sub(format!("-{suffix}").len());
    let mut truncated = fragment.to_owned();
    truncated.truncate(keep);
    while truncated.ends_with('-') {
        truncated.pop();
    }
    format!("{truncated}-{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_from_the_local_part() {
        assert_eq!(slug_fragment("asep.haryana@example.com"), "asep-haryana");
        assert_eq!(slug_fragment("Asep_Haryana@example.com"), "asep-haryana");
    }

    #[test]
    fn collapses_and_trims_separators() {
        assert_eq!(slug_fragment("...asep...@x.com"), "asep");
        assert_eq!(slug_fragment("a  b@x.com"), "a-b");
    }

    #[test]
    fn a_short_fragment_falls_back() {
        assert_eq!(slug_fragment("ab@x.com"), FALLBACK_SLUG);
        assert_eq!(slug_fragment("@x.com"), FALLBACK_SLUG);
        assert_eq!(slug_fragment(""), FALLBACK_SLUG);
    }

    #[test]
    fn a_long_fragment_is_truncated_without_a_trailing_dash() {
        let long = format!("{}@x.com", "a".repeat(60));
        let slug = slug_fragment(&long);
        assert_eq!(slug.len(), MAX_SLUG_LENGTH);
        assert!(!slug.ends_with('-'));
    }

    #[test]
    fn suffixes_stay_within_the_limit() {
        let fragment = "a".repeat(MAX_SLUG_LENGTH);
        let slug = slug_with_suffix(&fragment, 42);
        assert!(slug.len() <= MAX_SLUG_LENGTH);
        assert!(slug.ends_with("-42"));
    }
}
