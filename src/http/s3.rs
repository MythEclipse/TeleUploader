//! The S3 surface: path parsing, authentication, and dispatch.
//!
//! ## Why this is one catch-all handler
//!
//! Every S3 operation shares one path grammar — `/{bucket}/{key}` with behaviour chosen by
//! the query string — so separate routes would each re-derive the bucket and key. One
//! dispatcher keeps that derivation in one place, which is where the security-relevant
//! decisions are.
//!
//! ## The order of checks is the contract
//!
//! 1. Percent-decode the path, and treat a malformed escape as `400 InvalidURI`. It used to
//!    escape as a 500, and aws-cli, rclone and the Docker registry client all retry a 500 —
//!    so a mistyped key became a retry storm.
//! 2. Answer `OPTIONS` with the CORS preflight before authentication, because a browser
//!    never sends credentials on a preflight.
//! 3. Verify the signature. The error code decides the status: `NotImplemented` is a 501,
//!    `InvalidURI` a 400, everything else a 403. Collapsing them into 403 told the client to
//!    fix its credentials when the request itself was wrong.
//! 4. Map the access key to its organization. A key the store does not know reaches no
//!    bucket at all.

use laravel::http::{Request, Response, StatusCode};
use laravel::prelude::Inject;
use uuid::Uuid;

use crate::config::TeleUploaderConfig;
use crate::http::s3_error::S3Error;
use crate::http::s3_headers;
use crate::services::s3::{self as operations, S3Context};
use crate::services::telegram::BotPool;
use crate::support::s3_signing::{self, CredentialResolver, HeaderAuthInput, PresignedInput};

/// The region every credential scope is compared against.
pub const REGION: &str = "us-east-1";

/// The parsed shape of an S3 path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Path {
    pub bucket: Option<String>,
    pub key: Option<String>,
    /// True when a segment could not be percent-decoded.
    pub malformed: bool,
}

/// Splits a path into bucket and key, decoding each key segment.
///
/// Decoding is per segment so an encoded `/` inside a key (`a%2Fb`) stays part of the key
/// rather than becoming a path separator.
///
/// The key keeps its empty segments and its trailing separator, because they are part of the
/// name: `a//b` and `dir/` are different keys from `a/b` and `dir`. Collapsing them silently
/// addressed a different object than the client signed for — a `PUT /bucket/a//b` overwrote
/// `a/b`, and a folder marker (`PUT /bucket/dir/`) was stored as an object named `dir` that no
/// delimiter listing could ever group again.
pub fn parse_s3_path(pathname: &str) -> S3Path {
    // Leading separators are noise before the bucket. Only the leading ones: every separator
    // after the bucket belongs to the key.
    let trimmed = pathname.trim_start_matches('/');

    let Some((bucket, rest)) = trimmed.split_once('/') else {
        return S3Path {
            bucket: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
            key: None,
            malformed: false,
        };
    };

    let bucket = bucket.to_owned();

    // `/bucket/` is a bucket-level request, not an object whose key is the empty string.
    if rest.is_empty() {
        return S3Path {
            bucket: Some(bucket),
            key: None,
            malformed: false,
        };
    }

    let mut decoded = Vec::with_capacity(rest.len());
    for segment in rest.split('/') {
        match s3_signing::decode_uri_component_safe(segment) {
            Some(value) => decoded.push(value),
            None => {
                return S3Path {
                    bucket: Some(bucket),
                    key: None,
                    malformed: true,
                };
            }
        }
    }

    S3Path {
        bucket: Some(bucket),
        key: Some(decoded.join("/")),
        malformed: false,
    }
}

/// Lowercases every header name, which is what the SigV4 canonical request needs.
pub fn headers_to_pairs(request: &Request) -> Vec<(String, String)> {
    request
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|v| (name.as_str().to_ascii_lowercase(), v.to_owned()))
        })
        .collect()
}

/// The query parameters as pairs, preserving duplicates.
///
/// A map would collapse a repeated parameter, and the canonical query string must include
/// every occurrence — that is how the client signed it.
pub fn query_pairs(request: &Request) -> Vec<(String, String)> {
    let Some(query) = request.uri().query() else {
        return Vec::new();
    };

    serde_urlencoded::from_str::<Vec<(String, String)>>(query).unwrap_or_else(|_| {
        // A malformed query is not worth a 500: fall back to a naive split so the signature
        // check sees the same values the client sent.
        query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| match pair.split_once('=') {
                Some((k, v)) => (
                    percent_encoding::percent_decode_str(k).decode_utf8_lossy().into_owned(),
                    percent_encoding::percent_decode_str(v).decode_utf8_lossy().into_owned(),
                ),
                None => (
                    percent_encoding::percent_decode_str(pair)
                        .decode_utf8_lossy()
                        .into_owned(),
                    String::new(),
                ),
            })
            .collect()
    })
}

/// The secret and organization for an access key.
///
/// The lookup order is the environment pair first, then `s3_credentials`. The environment
/// pair is what every existing aws-cli, rclone and Docker-registry client already uses, so
/// putting the database first would break every one of them until a row was seeded.
async fn resolve_access_key(config: &TeleUploaderConfig, access_key: &str) -> Option<(String, Uuid)> {
    if !config.s3_secret_key.is_empty()
        && crate::support::crypto::timing_safe_compare(access_key, &config.s3_access_key)
    {
        // The environment key belongs to the bootstrap organization: it predates tenancy and
        // has no row of its own.
        let organization_id = bootstrap_organization_id().await?;
        return Some((config.s3_secret_key.clone(), organization_id));
    }

    let row = laravel::db::query!(
        "SELECT secret_key, organization_id FROM s3_credentials WHERE access_key = {access_key} LIMIT 1"
    )
    .select_one()
    .await
    .ok()
    .flatten()?;

    let secret: String = row.try_get("secret_key").ok()?;
    let organization_id: Uuid = row.try_get("organization_id").ok()?;
    Some((secret, organization_id))
}

/// The bootstrap organization, exposed for the dashboard's auth-disabled path.
pub async fn bootstrap_organization_for(_config: &TeleUploaderConfig) -> Option<Uuid> {
    bootstrap_organization_id().await
}

/// The bootstrap organization every environment-key request belongs to.
async fn bootstrap_organization_id() -> Option<Uuid> {
    laravel::db::query!("SELECT id FROM organizations WHERE slug = 'default' LIMIT 1")
        .scalar::<Uuid>()
        .await
        .ok()
        .flatten()
}

/// A resolver that answers from one known secret.
struct FixedSecret(Option<String>);

impl CredentialResolver for FixedSecret {
    fn resolve_secret(&self, _access_key: &str) -> Option<String> {
        self.0.clone()
    }
}

/// Renders an error with the S3 response headers.
fn refuse(error: S3Error, request_id: &str) -> Response {
    let mut response = Response::new((
        error.status,
        crate::support::xml::s3_error_xml(error.code, &error.message, &error.resource, request_id),
    ));

    for (name, value) in s3_headers::base_headers(request_id) {
        response = response.with_header(name, value);
    }
    response.with_header("content-type", "application/xml")
}

/// Extracts the access key from a signed request, header or query form.
fn access_key_of(headers: &[(String, String)], query: &[(String, String)]) -> Option<String> {
    if let Some((_, value)) = query.iter().find(|(k, _)| k == "X-Amz-Credential") {
        return value.split('/').next().map(str::to_owned);
    }

    let (_, authorization) = headers.iter().find(|(k, _)| k == "authorization")?;
    let start = authorization.find("Credential=")? + "Credential=".len();
    let rest = &authorization[start..];
    let end = rest.find(',').unwrap_or(rest.len());
    rest[..end].trim().split('/').next().map(str::to_owned)
}

/// Whether a request carries an S3 signature, in either form.
///
/// This is what lets the SPA's `/` route and history fallback hand a signed request to the
/// S3 handler instead of answering it with HTML: S3's service-level ListBuckets is `GET /`,
/// which collides with the dashboard's own entry point.
pub fn carries_s3_signature(request: &Request) -> bool {
    let header = request
        .headers()
        .iter()
        .find(|(name, _)| name.as_str().eq_ignore_ascii_case("authorization"))
        .and_then(|(_, value)| value.to_str().ok());

    if header.is_some_and(|value| value.starts_with("AWS4-HMAC-SHA256")) {
        return true;
    }

    request
        .uri()
        .query()
        .is_some_and(|query| query.contains("X-Amz-Signature="))
}

/// The catch-all S3 handler.
///
/// `config` and `pool` arrive as `Inject` extractors, which is how the framework resolves a
/// container service into a handler. Reading them off `request.extension()` instead — the
/// first attempt — always returned `None`, because nothing ever put them there: the request
/// extensions are for per-request state, not for the container.
pub async fn handle_s3(
    config: Inject<TeleUploaderConfig>,
    pool: Inject<BotPool>,
    request: Request,
    virtual_host_bucket: Option<String>,
) -> Response {
    let config = config.clone();
    // `Inject<T>` converts into `Arc<T>`; the S3 path needs the Arc because a stream
    // holds a clone of it.
    let pool: std::sync::Arc<BotPool> = pool.into();

    let request_id = s3_headers::request_id();
    let pathname = request.uri().path().to_owned();

    let parsed = match &virtual_host_bucket {
        Some(bucket) => {
            let key = if pathname == "/" {
                None
            } else {
                match s3_signing::decode_uri_component_safe(pathname.trim_start_matches('/')) {
                    Some(decoded) => Some(decoded),
                    None => return refuse(S3Error::invalid_uri(&pathname), &request_id),
                }
            };
            S3Path {
                bucket: Some(bucket.clone()),
                key,
                malformed: false,
            }
        }
        None => parse_s3_path(&pathname),
    };

    if parsed.malformed {
        return refuse(S3Error::invalid_uri(&pathname), &request_id);
    }

    // A preflight is answered before authentication: a browser never sends credentials on
    // one, so requiring them would break every browser-based S3 client.
    if request.method() == laravel::http::Method::OPTIONS {
        let mut response = Response::new((StatusCode::NO_CONTENT, ""));
        for (name, value) in s3_headers::S3_CORS_HEADERS {
            response = response.with_header(*name, *value);
        }
        return response;
    }

    let headers = headers_to_pairs(&request);
    let query = query_pairs(&request);
    let is_presigned = query.iter().any(|(k, _)| k == "X-Amz-Signature");

    let Some(access_key) = access_key_of(&headers, &query) else {
        return refuse(S3Error::access_denied(&pathname), &request_id);
    };

    let Some((secret, organization_id)) = resolve_access_key(&config, &access_key).await else {
        return refuse(S3Error::signature_mismatch(&pathname), &request_id);
    };

    let resolver = FixedSecret(Some(secret));
    let host = headers
        .iter()
        .find(|(k, _)| k == "host")
        .map(|(_, v)| v.as_str())
        .unwrap_or_default();

    let result = if is_presigned {
        s3_signing::verify_presigned_url(
            PresignedInput {
                method: request.method().as_str(),
                path: &pathname,
                query: &query,
                headers: &headers,
                host,
                now: chrono::Utc::now(),
            },
            &resolver,
            REGION,
        )
    } else {
        s3_signing::verify_header_signature(
            HeaderAuthInput {
                method: request.method().as_str(),
                path: &pathname,
                query: &query,
                headers: &headers,
                body: None,
                now: chrono::Utc::now(),
            },
            &resolver,
            REGION,
        )
    };

    if !result.is_valid {
        // The error code decides the status. A malformed escape is a 400 and an unsupported
        // payload encoding a 501; collapsing either into 403 told the client to fix its
        // credentials when the request was the problem.
        let error = match result.error_code {
            Some("NotImplemented") => {
                S3Error::not_implemented("aws-chunked streaming payloads are not supported.", &pathname)
            }
            Some("InvalidURI") => S3Error::invalid_uri(&pathname),
            Some("RequestExpired") => S3Error::request_expired(&pathname),
            Some("BadDigest") => S3Error::bad_digest(&pathname),
            Some(code) => S3Error::new(code, "Authentication required", StatusCode::FORBIDDEN, &pathname),
            None => S3Error::access_denied(&pathname),
        };

        return refuse(error, &request_id);
    }

    let context = S3Context {
        organization_id,
        request_id: request_id.clone(),
        region: REGION.to_owned(),
        pool,
    };

    match operations::dispatch(
        &context,
        request,
        parsed.bucket.as_deref(),
        parsed.key.as_deref(),
        &query,
        &headers,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => refuse(error, &request_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_root() {
        assert_eq!(
            parse_s3_path("/"),
            S3Path {
                bucket: None,
                key: None,
                malformed: false
            }
        );
    }

    #[test]
    fn parses_a_bucket_only() {
        assert_eq!(
            parse_s3_path("/assets"),
            S3Path {
                bucket: Some("assets".to_owned()),
                key: None,
                malformed: false
            }
        );
    }

    #[test]
    fn parses_a_nested_key() {
        assert_eq!(
            parse_s3_path("/assets/img/logo.png"),
            S3Path {
                bucket: Some("assets".to_owned()),
                key: Some("img/logo.png".to_owned()),
                malformed: false
            }
        );
    }

    #[test]
    fn keeps_an_encoded_slash_inside_the_key() {
        assert_eq!(
            parse_s3_path("/assets/a%2Fb"),
            S3Path {
                bucket: Some("assets".to_owned()),
                key: Some("a/b".to_owned()),
                malformed: false
            }
        );
    }

    #[test]
    fn a_malformed_escape_is_reported_not_panicked() {
        let parsed = parse_s3_path("/assets/%ZZ");
        assert!(parsed.malformed);
        assert_eq!(parsed.bucket.as_deref(), Some("assets"));
    }

    #[test]
    fn an_encoded_space_decodes() {
        assert_eq!(parse_s3_path("/b/my%20file.txt").key.as_deref(), Some("my file.txt"));
    }

    /// An empty interior segment is part of the key.
    ///
    /// `filter(|s| !s.is_empty())` used to drop it, so `PUT /b/a//b` wrote the object `a/b`:
    /// a client tidying up a key with a doubled separator silently overwrote an unrelated
    /// object instead of creating its own.
    #[test]
    fn an_empty_interior_segment_is_kept() {
        assert_eq!(parse_s3_path("/b/a//b").key.as_deref(), Some("a//b"));
        assert_eq!(parse_s3_path("/b//a").key.as_deref(), Some("/a"));
    }

    /// A trailing separator names a different object than the same key without it.
    ///
    /// It is also the folder marker every recursive client writes: dropping it stored the
    /// marker as an object called `dir`, which no `delimiter=/` listing could group.
    #[test]
    fn a_trailing_separator_is_kept() {
        assert_eq!(parse_s3_path("/b/dir/").key.as_deref(), Some("dir/"));
        assert_eq!(parse_s3_path("/b/dir/sub/").key.as_deref(), Some("dir/sub/"));
        // `/b/` itself is a bucket request, not an object with an empty key.
        assert_eq!(parse_s3_path("/b/").key, None);
        assert_eq!(parse_s3_path("/b/").bucket.as_deref(), Some("b"));
        // `/b//` names the key `/`.
        assert_eq!(parse_s3_path("/b//").key.as_deref(), Some("/"));
    }

    #[test]
    fn the_access_key_comes_from_either_form() {
        let header = vec![(
            "authorization".to_owned(),
            "AWS4-HMAC-SHA256 Credential=AKID/20260101/us-east-1/s3/aws4_request, \
             SignedHeaders=host, Signature=abc"
                .to_owned(),
        )];
        assert_eq!(access_key_of(&header, &[]).as_deref(), Some("AKID"));

        let query = vec![(
            "X-Amz-Credential".to_owned(),
            "QKEY/20260101/us-east-1/s3/aws4_request".to_owned(),
        )];
        assert_eq!(access_key_of(&[], &query).as_deref(), Some("QKEY"));

        assert_eq!(access_key_of(&[], &[]), None);
    }
}
