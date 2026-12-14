//! The `web` route group: the dashboard, the public download links, and `/health`.
//!
//! The S3 surface lives in its own group (`routes/s3.rs`) rather than here, because this
//! group runs `PreventRequestForgery` and every S3 write is a non-GET request that carries a
//! signature instead of a CSRF token. Keeping S3 out of this group is what makes writes work
//! at all.
//!
//! Order within the group still matters: `/assets/…` and `/f/…` are declared before the
//! history fallback, so a build artifact or a download link is never answered with
//! `index.html`.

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
}
