//! The `web` route group: the dashboard pages and the public download links.
//!
//! These routes render Inertia pages, so each handler answers with the page component and
//! the props that component needs. There is no JSON API behind the dashboard and no
//! client-side router: Inertia's own navigation handles a click, and the server decides
//! what each page sees.
//!
//! ## Why every page lives under `/app`
//!
//! S3 path-style addressing owns the root namespace: `/{bucket}` is a bucket and
//! `/{bucket}/{key…}` is an object, matched by the catch-all in `routes/s3.rs`. A page at
//! `/{orgSlug}/dashboard` would therefore be ambiguous with bucket `<orgSlug>`, key
//! `dashboard` — and the router refuses to register it at all ("Insertion failed due to
//! conflict with previously registered route"). That is the router being right: the two
//! URL spaces genuinely overlap. A static `/app` prefix separates them for good, so a page
//! can never be parsed as an object and an object can never be parsed as a page.
//!
//! The S3 surface is also not in this group for a second reason: this group runs
//! `PreventRequestForgery`, and every S3 write is a non-GET request that carries a SigV4
//! signature instead of a CSRF token.
//!
//! Order within the group still matters: `/f/{id}` is declared before the fallback, so a
//! download link is never answered with a page.

use laravel::prelude::*;

use crate::http::handlers;

pub fn routes(route: &mut Router) {
    // The bare health endpoint, at `/health`, with no `/api` prefix. The deploy probes this
    // path and a monitor polls it; registering it in the `api` group would serve it at
    // `/api/health` only, and the probe would read a page instead of a health report.
    route.get("/health", handlers::health::health);

    // Prometheus metrics for the observability platform. Unauthenticated like `/health`,
    // and declared here so the S3 catch-all never parses `/metrics` as a bucket name.
    route.get("/metrics", handlers::metrics::show);

    // The public home: the file explorer, open to anyone. A signed request on this path is
    // S3's ListBuckets and `root` hands it to the S3 handler instead of rendering the page.
    route
        .get("/", handlers::pages::root)
        .with_head(crate::http::head::home_head());

    // The public uploader, on a page of its own.
    //
    // `/upload` is a static prefix, so it cannot be read as a bucket name — but it sits in
    // the S3 namespace, so it MUST be registered before the S3 catch-all (it is: this group
    // is registered first in `app.rs`). Without its own URL the uploader existed only inside
    // the file list, which meant a visitor handed this site's address had nothing to open.
    route
        .get("/upload", handlers::pages::upload)
        .with_head(crate::http::head::upload_head());

    // Sign-in.
    route
        .get("/app/login", handlers::pages::login)
        .with_head(crate::http::head::login_head());

    // The signed-in workspace pages, under the static `/app` prefix that keeps them out of
    // the S3 namespace.
    route
        .get("/app/{orgSlug}/dashboard", handlers::pages::dashboard)
        .with_head(crate::http::head::private_head());
    route
        .get("/app/{orgSlug}/b/{bucketName}", handlers::pages::bucket)
        .with_head(crate::http::head::private_head());

    // Uploading into a bucket from the dashboard.
    //
    // This is a POST in the `web` group, so it carries a CSRF token like every other page
    // mutation, and the handler resolves the tenant from the session. It replaces the
    // presign flow `QuickUpload` used to call — a route that never existed in this port, so
    // every upload from the bucket page answered 404.
    route.post("/app/{orgSlug}/b/{bucketName}/upload", handlers::bucket_upload::upload);

    // The dashboard's write endpoints.
    //
    // Every control on the dashboard and bucket pages posts to one of these, and none of
    // them was registered — so "New bucket", the revoke-key button and the delete/move
    // actions all answered 403 against production while the pages rendered perfectly. The
    // services in `services::usage` already implemented the work; these routes are the HTTP
    // layer that was missing. They are POST/DELETE in the `web` group, so each carries the
    // CSRF token like every other page mutation.
    route.post("/app/{orgSlug}/buckets", handlers::console::create_bucket);
    route.delete("/app/{orgSlug}/buckets/{bucketName}", handlers::console::delete_bucket);
    route.post(
        "/app/{orgSlug}/buckets/{bucketName}/move",
        handlers::console::move_object,
    );
    route.delete(
        "/app/{orgSlug}/buckets/{bucketName}/objects/{*key}",
        handlers::console::delete_object,
    );
    route.post("/app/{orgSlug}/credentials", handlers::console::create_credential);
    route.delete("/app/{orgSlug}/credentials/{id}", handlers::console::delete_credential);

    // Signing out, from the shell's account menu.
    //
    // `actions.ts::logout` posts here and only `/api/v1/auth/logout` existed, so the button
    // answered 403 and the visitor stayed signed in.
    route.post("/logout", handlers::console::logout);

    // Public download links: `/f/<public_id>` and `/f/<token>.<ext>`. Static prefix, so it
    // cannot collide with a bucket name.
    route.get("/f/{id}", handlers::download::show);

    route.fallback(async || laravel::abort(404));
}
