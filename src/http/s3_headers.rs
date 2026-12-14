//! The headers every S3 response carries.
//!
//! The S3 surface answers its own preflights with these, so the framework's CORS
//! middleware never sees it. `server: AmazonS3` is deliberate: several clients sniff it,
//! and the original service sent it.

use crate::support::crypto::random_token;

/// The CORS headers on every S3 response.
pub const S3_CORS_HEADERS: &[(&str, &str)] = &[
    ("access-control-allow-origin", "*"),
    ("access-control-allow-methods", "GET, PUT, HEAD, DELETE, POST, OPTIONS"),
    (
        "access-control-allow-headers",
        "Authorization, Content-Type, Content-MD5, Range, If-Match, If-None-Match, \
         If-Modified-Since, If-Unmodified-Since, X-Amz-*, x-amz-*",
    ),
    (
        "access-control-expose-headers",
        "Accept-Ranges, Content-Length, Content-Range, Content-Type, ETag, Last-Modified, \
         x-amz-id-2, x-amz-request-id",
    ),
    ("access-control-max-age", "86400"),
];

/// A fresh request id, used for `x-amz-request-id` and in error documents.
pub fn request_id() -> String {
    random_token(12)
}

/// The CORS headers plus the request id and `server`, before the caller's own headers.
pub fn base_headers(request_id: &str) -> Vec<(&'static str, String)> {
    let mut headers: Vec<(&'static str, String)> = S3_CORS_HEADERS
        .iter()
        .map(|(name, value)| (*name, (*value).to_owned()))
        .collect();

    headers.push(("server", "AmazonS3".to_owned()));

    if !request_id.is_empty() {
        headers.push(("x-amz-request-id", request_id.to_owned()));
        headers.push(("x-amz-id-2", format!("{request_id}+{}", random_token(12))));
    }

    headers
}
