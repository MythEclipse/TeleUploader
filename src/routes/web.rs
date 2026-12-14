//! The `web` route group: the SPA, the public download links, and the S3 surface.
//!
//! Order matters and is kept from `presentation/http/app.ts`:
//!
//! 1. the SPA's static assets and its history fallback,
//! 2. the public download route `/f/{id}`,
//! 3. the S3 surface as the **last** route, because its `/{bucket}/{key}` wildcard would
//!    otherwise swallow `/f/…` and every SPA path.
//!
//! The S3 surface is registered here rather than in `api` because it is not a JSON API: it
//! answers with XML and raw bytes, and the framework's JSON middleware must not touch it.

use laravel::routing::Router;

use crate::http::handlers;

pub fn routes(route: &mut Router) {
    // The bare health endpoint, at `/health`, with no `/api` prefix. The deploy probes this
    // path and a monitor polls it; registering it in the `api` group would serve it at
    // `/api/health` only, and the probe would read the SPA fallback or the S3 catch-all
    // instead of a health report.
    route.get("/health", handlers::health::health);

    // The dashboard SPA. Its history fallback must come before the catch-all, or a deep
    // link would be parsed as an S3 bucket.
    route.get("/", handlers::spa::index);
    route.get("/assets/{*path}", handlers::spa::asset);
    route.fallback(handlers::spa::fallback);

    // Public download links: `/f/<public_id>` and `/f/<token>.<ext>`.
    route.get("/f/{id}", handlers::download::show);

    // Last: the S3 surface. `any` covers every method the protocol uses — GET, HEAD, PUT,
    // POST, DELETE and the CORS preflight OPTIONS — which is why it is one registration
    // rather than five. Nothing may be registered after it.
    route.any("/{*path}", handlers::s3::dispatch);
}
