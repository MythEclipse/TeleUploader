//! The `api` route group.
//!
//! This holds the machine-facing endpoints only: the OAuth flow, the session inspection, and
//! the public uploader. The dashboard is not here — its pages render through Inertia in
//! `routes/web.rs`, so there is no JSON API for a browser to call.
//!
//! The `api` group runs no CSRF protection, which is correct for a caller that carries a
//! token rather than a session cookie — and equally correct for the public uploader, which
//! any visitor may use and which therefore has no session to take a token from.

use std::time::Duration;

use laravel::http::middleware::{LimitBody, LimitUploads, Timeout};
use laravel::routing::Router;

use crate::http::handlers;

/// How long one public upload may take.
///
/// The framework's default is 30 seconds, and an upload is not one round trip: every chunk
/// is a separate `sendDocument` to Telegram, and a multi-hundred-megabyte file over a slow
/// link is minutes of legitimate work. Ten minutes matches the S3 surface's own ceiling, so
/// the two write paths do not disagree about how long "still working" lasts.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);

pub fn routes(route: &mut Router, max_request_body_bytes: u64) {
    // NOTE: everything here is served under /api. The framework prefixes an `api` group,
    // so `route.get("/health", …)` is `/api/health`, NOT `/health`. The bare `/health`
    // that a monitor and the deploy probe use is registered in `web::routes`.

    // Google sign-in. Both halves are needed: the start mints the state/nonce/PKCE row and
    // the callback consumes it, so registering one without the other would leave a flow that
    // cannot complete.
    route.get("/v1/auth/google", handlers::auth::google_start);
    route.get("/v1/auth/google/callback", handlers::auth::google_callback);

    // Session inspection and logout.
    route.get("/v1/auth/session", handlers::auth::session);
    route.post("/v1/auth/logout", handlers::auth::logout);

    // THE PUBLIC UPLOADER.
    //
    // The TypeScript service answered `POST /api/upload`, the home page's form posted to it,
    // and the port removed the route while keeping the form — so the form posted to nothing
    // and the only write path left was the S3 surface with an access key. This is that route
    // restored, at the same path with the same body shapes and the same response.
    //
    // ## The limits come from configuration, not from a number typed here
    //
    // A route-level limit is the only one the framework enforces before the body is read, so
    // it has to be the real ceiling. Baking a constant in would silently disagree with
    // `MAX_REQUEST_BODY_BYTES` the moment an operator changes it — the route would refuse a
    // file the handler would have accepted, or admit one it would reject. The value is read
    // from the same section the handler reads, so there is one authority.
    //
    // ## The two limits are different on purpose
    //
    // `LimitUploads` bounds the multipart form, whose file parts stream to a temporary file,
    // so it takes the configured ceiling — a legitimate upload may be large.
    //
    // `LimitBody` bounds a JSON body, which is read into memory WHOLE before the handler runs.
    // `MAX_REQUEST_BODY_BYTES` defaults to 2 GiB; admitting that as JSON would let one request
    // allocate 2 GiB against this process's memory limit and be OOM-killed instead of answered.
    // So the JSON ceiling comes from the handler's own decoded limit, which is the same
    // constant the handler checks after decoding — one authority for both sides.
    let upload_limit = usize::try_from(max_request_body_bytes).unwrap_or(usize::MAX);

    route
        .middleware((
            LimitBody::bytes(handlers::upload::JSON_BODY_LIMIT_BYTES),
            LimitUploads::bytes(upload_limit),
            Timeout::after(UPLOAD_TIMEOUT),
        ))
        .group(|route| {
            route.post("/upload", handlers::upload::upload);
        });

    // There is no dashboard JSON API. The pages are rendered by `routes/web.rs`, and the
    // only remaining `/api/v1` routes are the ones the OAuth flow and a scripted client
    // need: the sign-in halves and the session inspection.
    //
    // `/api/v1/files/public` is gone with the SPA — the public listing is a page prop now.
}
