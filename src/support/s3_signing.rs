//! AWS Signature Version 4 verification for the S3 surface.
//!
//! This is a port of `presentation/s3/auth.ts`. Every rule it enforced is preserved,
//! because each one closes a hole that was found in production:
//!
//! * `host` must appear in `SignedHeaders`. Omitting it would let a signature be replayed
//!   against a different host.
//! * The credential-scope region is compared in constant time, and `service`/`termination`
//!   must be exactly `s3`/`aws4_request`.
//! * The date in the credential scope must equal the first eight characters of
//!   `x-amz-date`, so a signature cannot be re-scoped to another day.
//! * Header-authenticated requests must be within fifteen minutes of now. Presigned URLs
//!   are limited to seven days and must not be used before they were signed.
//! * A malformed percent escape is `InvalidURI`, never a panic and never a 500: aws-cli,
//!   rclone and the Docker registry client all retry a 500, so a mistyped key would become
//!   a retry storm.
//! * `x-amz-content-sha256` is taken from the header rather than recomputed, because that
//!   is what the client signed. The body hash is checked separately after streaming.

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::support::crypto::timing_safe_compare;

/// The service name in every credential scope this surface accepts.
const SERVICE: &str = "s3";
/// The scope terminator SigV4 requires.
const TERMINATION: &str = "aws4_request";
/// Fifteen minutes, the skew AWS allows for header-authenticated requests.
const MAX_CLOCK_SKEW_SECONDS: i64 = 15 * 60;
/// Seven days, the ceiling AWS puts on a presigned URL.
const MAX_PRESIGNED_EXPIRY_SECONDS: i64 = 604_800;

/// The outcome of a signature check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigV4Result {
    pub is_valid: bool,
    pub credential: Option<Credential>,
    pub error_code: Option<&'static str>,
}

impl SigV4Result {
    fn rejected(error_code: &'static str) -> Self {
        Self {
            is_valid: false,
            credential: None,
            error_code: Some(error_code),
        }
    }

    fn accepted(credential: Credential) -> Self {
        Self {
            is_valid: true,
            credential: Some(credential),
            error_code: None,
        }
    }
}

/// The parts of a credential scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub access_key: String,
    pub date: String,
    pub region: String,
    pub service: String,
}

/// The credential scope plus the signature material, after parsing a header.
struct ParsedAuthorization {
    access_key: String,
    date: String,
    region: String,
    service: String,
    termination: String,
    signed_headers: String,
    signature: String,
}

/// Splits `<key>/<date>/<region>/<service>/<termination>`.
fn parse_credential_scope(scope: &str) -> Option<(String, String, String, String, String)> {
    let parts: Vec<&str> = scope.split('/').collect();
    if parts.len() != 5 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    Some((
        parts[0].to_owned(),
        parts[1].to_owned(),
        parts[2].to_owned(),
        parts[3].to_owned(),
        parts[4].to_owned(),
    ))
}

/// Extracts `Credential`, `SignedHeaders` and `Signature` from the Authorization header.
fn parse_authorization_header(value: &str) -> Option<ParsedAuthorization> {
    let field = |name: &str| -> Option<String> {
        let needle = format!("{name}=");
        let start = value.find(&needle)? + needle.len();
        let rest = &value[start..];
        let end = rest.find(',').unwrap_or(rest.len());
        let trimmed = rest[..end].trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };

    let (access_key, date, region, service, termination) = parse_credential_scope(&field("Credential")?)?;

    Some(ParsedAuthorization {
        access_key,
        date,
        region,
        service,
        termination,
        signed_headers: field("SignedHeaders")?,
        signature: field("Signature")?,
    })
}

/// Percent-decodes a URI, returning `None` for a malformed escape or a NUL.
///
/// `decodeURIComponent` throws on a lone `%`, an incomplete escape, or invalid UTF-8, and
/// a path is entirely attacker-controlled. Substituting U+FFFD would silently address a
/// different object key, so the caller must reject instead.
pub fn decode_uri_component_safe(value: &str) -> Option<String> {
    if value.contains('\0') {
        return None;
    }

    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' {
            // A `%` must be followed by exactly two hex digits.
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = (bytes[index + 1] as char).to_digit(16)?;
            let low = (bytes[index + 2] as char).to_digit(16)?;
            out.push((high * 16 + low) as u8);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }

    let decoded = String::from_utf8(out).ok()?;
    if decoded.contains('\0') {
        return None;
    }
    Some(decoded)
}

/// Normalizes a URI the way SigV4 requires: decode, drop `.` and `..` segments, then encode
/// every remaining segment again.
///
/// Empty segments are preserved because the SDK signs them.
///
/// The re-encoding is what makes a key with a space or any other non-unreserved character
/// verify: a client signs the URI-encoded path (`/b/a%20b`), and the canonical request must
/// carry exactly that form. Decoding without re-encoding left a literal space in the
/// canonical URI, so every signature for a key containing one was refused with
/// `SignatureDoesNotMatch`.
pub fn normalize_uri(uri: &str) -> Option<String> {
    if uri.is_empty() {
        return Some("/".to_owned());
    }

    let decoded = decode_uri_component_safe(uri)?;
    let mut result: Vec<String> = Vec::new();

    for segment in decoded.split('/') {
        match segment {
            "." => continue,
            ".." => {
                result.pop();
            }
            other => result.push(aws_encode(other)),
        }
    }

    let joined = result.join("/");
    Some(if joined.is_empty() { "/".to_owned() } else { joined })
}

/// AWS's URI encoding: RFC 3986 unreserved plus the extra characters `encodeURIComponent`
/// leaves alone, minus `! ' ( ) *` which SigV4 requires escaped.
pub fn aws_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Builds the canonical query string: encode, sort by encoded `key=value`, join with `&`.
pub fn build_canonical_query_string(params: &[(String, String)], exclude: &[&str]) -> String {
    let mut pairs: Vec<(String, String)> = params
        .iter()
        .filter(|(k, _)| !exclude.iter().any(|e| e == k))
        .map(|(k, v)| (aws_encode(k), aws_encode(v)))
        .collect();

    // AWS compares the encoded `key=value` pair, not the key alone.
    pairs.sort();

    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Builds the canonical request document.
fn build_canonical_request(
    method: &str,
    canonical_uri: &str,
    canonical_query_string: &str,
    signed_headers: &str,
    headers: &[(String, String)],
    hashed_payload: &str,
) -> String {
    let lookup = |name: &str| -> &str {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    };

    let canonical_headers = signed_headers
        .split(';')
        .map(|name| format!("{}:{}\n", name.to_ascii_lowercase(), lookup(name).trim()))
        .collect::<Vec<_>>()
        .join("");

    format!(
        "{method}\n{canonical_uri}\n{canonical_query_string}\n{canonical_headers}\n{signed_headers}\n{hashed_payload}"
    )
}

/// Derives the SigV4 signing key: HMAC chain over date, region, service, terminator.
fn signing_key(secret: &str, date_stamp: &str, region: &str) -> Vec<u8> {
    let hmac = |key: &[u8], message: &str| -> Vec<u8> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
        mac.update(message.as_bytes());
        mac.finalize().into_bytes().to_vec()
    };

    let key = hmac(format!("AWS4{secret}").as_bytes(), date_stamp);
    let key = hmac(&key, region);
    let key = hmac(&key, SERVICE);
    hmac(&key, TERMINATION)
}

fn hmac_hex(key: &[u8], message: &str) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

fn sha256_hex(payload: &str) -> String {
    hex::encode(Sha256::digest(payload.as_bytes()))
}

/// Parses `YYYYMMDDTHHmmssZ`.
pub fn parse_amz_date(value: &str) -> Option<DateTime<Utc>> {
    if value.len() != 16 || !value.ends_with('Z') || value.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%SZ").ok()?;
    Some(Utc.from_utc_datetime(&naive))
}

fn signed_headers_include_host(signed_headers: &str) -> bool {
    signed_headers.split(';').any(|name| name.eq_ignore_ascii_case("host"))
}

/// Resolves the secret for an access key, or `None` when the key is unknown.
///
/// This is a trait rather than a fixed pair because the credential store can change
/// (environment pair today, database rows for dashboard-issued keys) without touching a
/// single signed byte: the secret reaches only `signing_key`.
pub trait CredentialResolver {
    fn resolve_secret(&self, access_key: &str) -> Option<String>;
}

/// A resolver backed by the configured access key and secret.
pub struct StaticCredentials {
    pub access_key: String,
    pub secret_key: String,
}

impl CredentialResolver for StaticCredentials {
    fn resolve_secret(&self, access_key: &str) -> Option<String> {
        if !self.secret_key.is_empty() && timing_safe_compare(access_key, &self.access_key) {
            Some(self.secret_key.clone())
        } else {
            None
        }
    }
}

/// Everything the header verifier needs from the request.
pub struct HeaderAuthInput<'a> {
    pub method: &'a str,
    /// Path and query exactly as they arrived.
    pub path: &'a str,
    pub query: &'a [(String, String)],
    pub headers: &'a [(String, String)],
    /// The body, when it is small enough to have been buffered.
    pub body: Option<&'a [u8]>,
    pub now: DateTime<Utc>,
}

/// Verifies a header-authenticated SigV4 request.
pub fn verify_header_signature(
    input: HeaderAuthInput<'_>,
    resolver: &dyn CredentialResolver,
    region: &str,
) -> SigV4Result {
    let header = |name: &str| -> Option<&str> {
        input
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };

    let Some(authorization) = header("authorization") else {
        return SigV4Result::rejected("AccessDenied");
    };
    if !authorization.starts_with("AWS4-HMAC-SHA256") {
        return SigV4Result::rejected("AccessDenied");
    }
    let Some(parsed) = parse_authorization_header(authorization) else {
        return SigV4Result::rejected("AccessDenied");
    };

    // An unknown key is rejected before any signature work.
    let Some(secret) = resolver.resolve_secret(&parsed.access_key) else {
        return SigV4Result::rejected("SignatureDoesNotMatch");
    };

    if !timing_safe_compare(&parsed.region, region) || parsed.service != SERVICE || parsed.termination != TERMINATION {
        return SigV4Result::rejected("SignatureDoesNotMatch");
    }

    if !signed_headers_include_host(&parsed.signed_headers) {
        return SigV4Result::rejected("AccessDenied");
    }

    let Some(canonical_uri) = normalize_uri(input.path) else {
        return SigV4Result::rejected("InvalidURI");
    };
    let canonical_query_string = build_canonical_query_string(input.query, &[]);

    if header("x-amz-content-sha256").is_some_and(|v| v.starts_with("STREAMING-")) {
        return SigV4Result::rejected("NotImplemented");
    }

    // The client signed the header value, so that value goes into the canonical request.
    // The real body hash is checked separately, after streaming.
    let hashed_payload = match header("x-amz-content-sha256") {
        Some(value) => value.to_owned(),
        None => {
            let body = input.body.unwrap_or(&[]);
            hex::encode(Sha256::digest(body))
        }
    };

    let canonical_request = build_canonical_request(
        input.method,
        &canonical_uri,
        &canonical_query_string,
        &parsed.signed_headers,
        input.headers,
        &hashed_payload,
    );
    let hashed_canonical_request = sha256_hex(&canonical_request);

    let amz_date = header("x-amz-date").or_else(|| header("date")).unwrap_or("");

    if !amz_date.is_empty() {
        if let Some(request_date) = parse_amz_date(amz_date) {
            let skew = (input.now - request_date).num_seconds().abs();
            if skew > MAX_CLOCK_SKEW_SECONDS {
                return SigV4Result::rejected("RequestExpired");
            }
        }

        // The scope date must be the request date, or a signature could be re-scoped.
        if amz_date.len() >= 8 && amz_date[..8] != parsed.date {
            return SigV4Result::rejected("SignatureDoesNotMatch");
        }
    }

    let credential_scope = format!("{}/{region}/{SERVICE}/{TERMINATION}", parsed.date);
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{hashed_canonical_request}");

    let key = signing_key(&secret, &parsed.date, region);
    let expected = hmac_hex(&key, &string_to_sign);

    if !timing_safe_compare(&expected, &parsed.signature) {
        return SigV4Result::rejected("SignatureDoesNotMatch");
    }

    SigV4Result::accepted(Credential {
        access_key: parsed.access_key,
        date: parsed.date,
        region: parsed.region,
        service: parsed.service,
    })
}

/// Everything the presigned verifier needs.
pub struct PresignedInput<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a [(String, String)],
    pub headers: &'a [(String, String)],
    pub host: &'a str,
    pub now: DateTime<Utc>,
}

/// Verifies a presigned (`X-Amz-Signature` in the query) request.
pub fn verify_presigned_url(input: PresignedInput<'_>, resolver: &dyn CredentialResolver, region: &str) -> SigV4Result {
    let param = |name: &str| -> Option<&str> { input.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()) };

    let (Some(algorithm), Some(credential), Some(signed_headers), Some(signature), Some(expires_text), Some(amz_date)) = (
        param("X-Amz-Algorithm"),
        param("X-Amz-Credential"),
        param("X-Amz-SignedHeaders"),
        param("X-Amz-Signature"),
        param("X-Amz-Expires"),
        param("X-Amz-Date"),
    ) else {
        return SigV4Result::rejected("AccessDenied");
    };

    if algorithm != "AWS4-HMAC-SHA256" {
        return SigV4Result::rejected("AccessDenied");
    }

    let Ok(expires) = expires_text.parse::<i64>() else {
        return SigV4Result::rejected("AccessDenied");
    };
    let Some(signed_at) = parse_amz_date(amz_date) else {
        return SigV4Result::rejected("AccessDenied");
    };
    if expires <= 0 || expires > MAX_PRESIGNED_EXPIRY_SECONDS {
        return SigV4Result::rejected("AccessDenied");
    }
    if input.now > signed_at + chrono::Duration::seconds(expires) {
        return SigV4Result::rejected("AccessDenied");
    }
    // A URL presented before the moment it was signed was either minted for later (a token
    // replayed too early) or signed by a clock that is wrong by more than the fifteen minutes
    // a header-authenticated request is allowed. The same tolerance applies in both
    // directions, so a client a few minutes fast is not locked out.
    if signed_at > input.now + chrono::Duration::seconds(MAX_CLOCK_SKEW_SECONDS) {
        return SigV4Result::rejected("AccessDenied");
    }

    let Some((access_key, date_stamp, credential_region, service, termination)) = parse_credential_scope(credential)
    else {
        return SigV4Result::rejected("AccessDenied");
    };

    let Some(secret) = resolver.resolve_secret(&access_key) else {
        return SigV4Result::rejected("SignatureDoesNotMatch");
    };
    if !timing_safe_compare(&credential_region, region) || service != SERVICE || termination != TERMINATION {
        return SigV4Result::rejected("SignatureDoesNotMatch");
    }

    if !signed_headers_include_host(signed_headers) {
        return SigV4Result::rejected("AccessDenied");
    }

    let header = |name: &str| -> &str {
        input
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    };

    let canonical_headers = signed_headers
        .split(';')
        .filter(|name| !name.is_empty())
        .map(|name| {
            let lower = name.to_ascii_lowercase();
            let value = if lower == "host" {
                let from_header = header("host");
                if from_header.is_empty() {
                    input.host
                } else {
                    from_header
                }
            } else {
                header(&lower)
            };
            format!("{lower}:{}\n", value.trim())
        })
        .collect::<Vec<_>>()
        .join("");

    let Some(presigned_uri) = normalize_uri(input.path) else {
        return SigV4Result::rejected("InvalidURI");
    };

    let canonical_query_string = build_canonical_query_string(input.query, &["X-Amz-Signature"]);
    let canonical_request = format!(
        "{}\n{presigned_uri}\n{canonical_query_string}\n{canonical_headers}\n{signed_headers}\nUNSIGNED-PAYLOAD",
        input.method
    );
    let hashed_canonical_request = sha256_hex(&canonical_request);
    let credential_scope = format!("{date_stamp}/{region}/{SERVICE}/{TERMINATION}");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{hashed_canonical_request}");

    let key = signing_key(&secret, &date_stamp, region);
    let expected = hmac_hex(&key, &string_to_sign);

    if !timing_safe_compare(&expected, signature) {
        return SigV4Result::rejected("SignatureDoesNotMatch");
    }

    SigV4Result::accepted(Credential {
        access_key,
        date: date_stamp,
        region: region.to_owned(),
        service: SERVICE.to_owned(),
    })
}

/// Whether the request carries an S3 authorization header.
pub fn is_s3_request(headers: &[(String, String)]) -> bool {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.starts_with("AWS4-HMAC-SHA256"))
        .unwrap_or(false)
}

/// Checks the streamed body against the hash the client signed.
///
/// `UNSIGNED-PAYLOAD` and `STREAMING-` values skip the check: the former never claimed a
/// hash, and the latter is rejected before verification anyway.
pub fn verify_body_hash(body_sha256: &str, headers: &[(String, String)]) -> Option<SigV4Result> {
    let claimed = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-amz-content-sha256"))
        .map(|(_, v)| v.as_str())?;

    if claimed == "UNSIGNED-PAYLOAD" || claimed.starts_with("STREAMING-") {
        return None;
    }
    if claimed != body_sha256 {
        return Some(SigV4Result::rejected("BadDigest"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A resolver that knows no key, so verification stops before any signature compare.
    struct NoCredentials;

    impl CredentialResolver for NoCredentials {
        fn resolve_secret(&self, _access_key: &str) -> Option<String> {
            None
        }
    }

    /// Builds a presigned query signed at `signed_at` with a one-hour expiry.
    fn presigned_query(signed_at: DateTime<Utc>) -> Vec<(String, String)> {
        let stamp = signed_at.format("%Y%m%dT%H%M%SZ").to_string();
        let date = signed_at.format("%Y%m%d").to_string();

        [
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_owned()),
            ("X-Amz-Credential", format!("AKID/{date}/us-east-1/s3/aws4_request")),
            ("X-Amz-Date", stamp),
            ("X-Amz-Expires", "3600".to_owned()),
            ("X-Amz-SignedHeaders", "host".to_owned()),
            ("X-Amz-Signature", "00".repeat(32)),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
    }

    /// A URL presented before it was signed is refused.
    ///
    /// The expiry was checked and the not-before rule was not, so a presigned URL minted for
    /// tomorrow worked today — and a skewed signing host was never noticed. The contrast in
    /// this test is what makes it specific: an in-window URL gets past the time checks and
    /// fails on the credential lookup instead.
    #[test]
    fn a_presigned_url_is_refused_before_it_was_signed() {
        let now = Utc::now();

        let future = verify_presigned_url(
            PresignedInput {
                method: "GET",
                path: "/bucket/key",
                query: &presigned_query(now + chrono::Duration::hours(2)),
                headers: &[],
                host: "s3.test",
                now,
            },
            &NoCredentials,
            "us-east-1",
        );
        assert!(!future.is_valid);
        assert_eq!(future.error_code, Some("AccessDenied"));

        let usable = verify_presigned_url(
            PresignedInput {
                method: "GET",
                path: "/bucket/key",
                query: &presigned_query(now - chrono::Duration::minutes(5)),
                headers: &[],
                host: "s3.test",
                now,
            },
            &NoCredentials,
            "us-east-1",
        );
        assert!(!usable.is_valid, "unknown credentials still fail the signature");
        assert_eq!(
            usable.error_code,
            Some("SignatureDoesNotMatch"),
            "an in-window URL must get past the time checks"
        );
    }

    /// A clock a few minutes fast is inside the same tolerance the header path allows.
    #[test]
    fn a_slightly_fast_clock_is_accepted_by_the_time_checks() {
        let now = Utc::now();

        let result = verify_presigned_url(
            PresignedInput {
                method: "GET",
                path: "/bucket/key",
                query: &presigned_query(now + chrono::Duration::minutes(5)),
                headers: &[],
                host: "s3.test",
                now,
            },
            &NoCredentials,
            "us-east-1",
        );

        assert_eq!(result.error_code, Some("SignatureDoesNotMatch"));
    }

    #[test]
    fn rejects_malformed_percent_escape() {
        assert_eq!(decode_uri_component_safe("/a/%ZZ"), None);
        assert_eq!(decode_uri_component_safe("/a/%E0%A4"), None);
        assert_eq!(decode_uri_component_safe("/a%00b"), None);
        assert_eq!(decode_uri_component_safe("/a%20b").as_deref(), Some("/a b"));
    }

    #[test]
    fn normalize_removes_dot_segments_but_keeps_empty() {
        assert_eq!(normalize_uri("/a/./b/../c").as_deref(), Some("/a/c"));
        assert_eq!(normalize_uri("/a//b/").as_deref(), Some("/a//b/"));
        assert_eq!(normalize_uri("").as_deref(), Some("/"));
    }

    /// The canonical URI carries the encoded path, not the decoded one.
    ///
    /// A client signs `/b/a%20b`; decoding without re-encoding produced a canonical URI with
    /// a literal space and every signature for such a key was refused.
    #[test]
    fn normalize_encodes_a_segment_that_was_percent_escaped() {
        assert_eq!(normalize_uri("/b/a%20b").as_deref(), Some("/b/a%20b"));
        assert_eq!(normalize_uri("/b/a b").as_deref(), Some("/b/a%20b"));
        assert_eq!(normalize_uri("/b/caf%C3%A9.txt").as_deref(), Some("/b/caf%C3%A9.txt"));
        // The slash between segments stays a separator, never `%2F`.
        assert_eq!(normalize_uri("/b/dir/a%20b.txt").as_deref(), Some("/b/dir/a%20b.txt"));
    }

    #[test]
    fn aws_encode_escapes_the_extra_four() {
        assert_eq!(aws_encode("a b!*()~"), "a%20b%21%2A%28%29~");
        assert_eq!(aws_encode("/"), "%2F");
    }

    #[test]
    fn canonical_query_sorts_by_encoded_pair() {
        let params = vec![
            ("b".to_owned(), "2".to_owned()),
            ("a".to_owned(), "1".to_owned()),
            ("X-Amz-Signature".to_owned(), "deadbeef".to_owned()),
        ];
        assert_eq!(build_canonical_query_string(&params, &["X-Amz-Signature"]), "a=1&b=2");
    }

    #[test]
    fn credential_scope_needs_five_parts() {
        assert!(parse_credential_scope("k/20260101/us-east-1/s3/aws4_request").is_some());
        assert!(parse_credential_scope("k/20260101/us-east-1/s3").is_none());
        assert!(parse_credential_scope("k//us-east-1/s3/aws4_request").is_none());
    }

    #[test]
    fn amz_date_parses_only_the_compact_form() {
        assert!(parse_amz_date("20260101T000000Z").is_some());
        assert!(parse_amz_date("2026-01-01T00:00:00Z").is_none());
    }

    #[test]
    fn unsigned_payload_skips_body_hash() {
        let headers = vec![("x-amz-content-sha256".to_owned(), "UNSIGNED-PAYLOAD".to_owned())];
        assert!(verify_body_hash("anything", &headers).is_none());
    }

    #[test]
    fn body_hash_mismatch_is_bad_digest() {
        let headers = vec![("x-amz-content-sha256".to_owned(), "aaa".to_owned())];
        let result = verify_body_hash("bbb", &headers).expect("mismatch must be reported");
        assert_eq!(result.error_code, Some("BadDigest"));
    }
}
