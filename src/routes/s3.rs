//! The S3 surface, in its own middleware-free group.
//!
//! ## Why not the `web` group
//!
//! `web` runs `PreventRequestForgery`, which rejects any non-GET request without a CSRF
//! token. Every S3 write carries a signature instead of a token, so with this surface in
//! `web` every write was answered with the framework's 403 page while reads worked: boto3
//! listed buckets fine and got "403 Forbidden" on create, put and delete.
//!
//! SigV4 is a stronger proof of intent than a CSRF token and there is no browser session to
//! protect, so the S3 surface runs with no middleware group at all — which also keeps the
//! session cookie machinery off the data plane.
//!
//! ## Why one catch-all
//!
//! Every S3 operation shares one path grammar — `/{bucket}/{key}` with behaviour chosen by
//! the query string — so separate routes would each re-derive the bucket and key. One
//! dispatcher keeps that derivation in one place, which is where the security-relevant
//! decisions are.
//!
//! ## Order
//!
//! This group is registered LAST, after `web` and `api`, so the specific routes those groups
//! declare are matched first. `any` covers every method the protocol uses: GET, HEAD, PUT,
//! POST, DELETE and the CORS preflight OPTIONS.

use std::time::Duration;

use laravel::http::middleware::{LimitBody, Timeout};
use laravel::routing::Router;

use crate::http::handlers;

/// How long an upload may take.
///
/// The framework's default is 30 seconds, which a real object upload exceeds: the bytes are
/// forwarded to Telegram in chunks, each one a separate round trip. Ten minutes covers a
/// multi-gigabyte upload over a slow link without leaving a dead request open indefinitely.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);

pub fn routes(route: &mut Router) {
    // A BODY LIMIT THAT MATCHES THE PROTOCOL.
    //
    // The framework's default LimitBody is 2 MB, so every UploadPart above 2 MB was answered
    // with 413 Content Too Large — the probe failed on its first 5 MiB part. S3 has no
    // per-request body cap of its own: a single PUT or UploadPart may carry an entire part,
    // and this service's own bound is TELEGRAM_CHUNK_SIZE_BYTES (19 MiB max, the Telegram
    // limit).
    //
    // `none()` rather than that number, deliberately: the chunk size is runtime config, and
    // baking it into a route would silently disagree with the config the upload path actually
    // enforces — the service refuses an oversized part itself, with an S3 XML error the client
    // can read, instead of a framework 413 with no S3 body. The per-chunk bound lives in one
    // place: the upload path.
    route
        .middleware((LimitBody::none(), Timeout::after(UPLOAD_TIMEOUT)))
        .group(|route| {
            route.any("/{*path}", handlers::s3::dispatch);
        });
}
