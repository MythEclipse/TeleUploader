//! The Vite build output.
//!
//! ## Why these files need a route of their own
//!
//! The framework serves `public/` as the router's FALLBACK — it runs only for a request no
//! route matched. The S3 surface registers `any("/{*path}")`, which matches every path, so
//! it shadowed the assets entirely: `GET /build/assets/app-<hash>.js` was parsed as bucket
//! `build` and answered with S3 XML `AccessDenied`. Every script and stylesheet on the page
//! was refused, so nothing rendered.
//!
//! `/build/{*path}` is registered before the catch-all, so the assets get the turn they
//! would otherwise never get.
//!
//! ## Why the path is re-validated here
//!
//! `{*path}` is user input and this handler reads from the filesystem. The path is decoded
//! once, `..` is refused before the join, and the resolved file must be a regular file — so
//! a crafted request cannot walk out of `public/build` and serve, say, the `.env`.
//!
//! ## Why the cache headers are set here and not by a middleware
//!
//! Measured against production before this existed: the build was 752 KB across 15 files and
//! every response carried only `etag` and `last-modified`, so a returning visitor revalidated
//! all of it — one round trip per file, per visit, for bytes that cannot have changed. Vite
//! writes a content hash into every filename, so a given URL's body is immutable by
//! construction: a changed file gets a new name and a new URL.
//!
//! `CacheHeaders` would be the framework way, but it is per-route middleware and the doc is
//! explicit that `public` belongs only on routes outside the `web` group — while the one
//! exception in this directory, `manifest.json`, must NOT be cached, because the server reads
//! it to find the current hashes. The decision is therefore per file, and this handler is the
//! only place that knows which file it is answering.

use laravel::http::{File, Request, Response};
use laravel::prelude::*;

use crate::support::paths::public_file_exists;

/// One year, in seconds.
///
/// The maximum the HTTP spec treats as sane, and it is safe only because the name carries a
/// content hash. `immutable` additionally tells the browser not to revalidate even on a
/// reload, which is the part that actually removes the request.
const IMMUTABLE_MAX_AGE: &str = "public, max-age=31536000, immutable";

/// Revalidate every time.
///
/// `manifest.json` is the map from a source path to its hashed output, and it is what the
/// server reads to know which asset URL belongs in the HTML. Pinning it for a year would
/// leave a visitor on the asset names of the deploy they first saw, so a new build would
/// never reach them — the one file here whose URL does not change when its contents do.
const MANIFEST_MAX_AGE: &str = "no-cache";

/// One day, in seconds, for brand artwork and root SEO static files.
const STATIC_ASSET_MAX_AGE: &str = "public, max-age=86400";

/// `GET /build/{*path}` — one file from the Vite build.
pub async fn build(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');

    // `public_file_exists` applies the traversal guards and resolves against the same
    // `public/` the framework's static server uses, so this accepts exactly the files that
    // would be servable if the catch-all were not in the way.
    if !public_file_exists(path) {
        return Response::new(StatusCode::NOT_FOUND);
    }

    let file = File::new(laravel::config().app.public_path(path));

    file.with_header("cache-control", cache_control_for(path))
        .into_response()
}

/// `GET /brand/{*path}` — static branding images under `public/brand/`.
pub async fn brand(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    if !path.starts_with("brand/") || !public_file_exists(path) {
        return Response::new(StatusCode::NOT_FOUND);
    }

    serve_static(path)
}

/// `GET /favicon.ico`, `/favicon.svg`, `/apple-touch-icon.png`, `/site.webmanifest`, `/robots.txt`.
pub async fn root_static(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    if !is_allowed_root_static(path) || !public_file_exists(path) {
        return Response::new(StatusCode::NOT_FOUND);
    }

    serve_static(path)
}

fn serve_static(path: &str) -> Response {
    let mut file =
        File::new(laravel::config().app.public_path(path)).with_header("cache-control", STATIC_ASSET_MAX_AGE);

    if let Some(content_type) = content_type_for_static(path) {
        file = file.content_type(content_type);
    }

    file.into_response()
}

fn is_allowed_root_static(path: &str) -> bool {
    matches!(
        path,
        "favicon.ico" | "favicon.svg" | "apple-touch-icon.png" | "site.webmanifest" | "robots.txt"
    )
}

fn content_type_for_static(path: &str) -> Option<&'static str> {
    if path == "site.webmanifest" {
        Some("application/manifest+json")
    } else if path == "robots.txt" {
        Some("text/plain; charset=utf-8")
    } else if path.ends_with(".svg") {
        Some("image/svg+xml")
    } else if path.ends_with(".ico") {
        Some("image/x-icon")
    } else if path.ends_with(".png") {
        Some("image/png")
    } else {
        None
    }
}

/// Whether this build path is the manifest, which must never be pinned.
///
/// Only the top-level `build/manifest.json` counts. A nested `manifest.json` — if a future
/// dependency ever ships one under `assets/` — is an ordinary hashed asset and gets the
/// immutable header, so matching the bare filename would silently make it revalidate.
fn is_manifest(path: &str) -> bool {
    path == "build/manifest.json"
}

/// The response headers this handler must produce for a given build path.
///
/// The decision is separated from the request so it can be asserted directly: the route
/// itself needs a live `public/` tree and an app instance, while the rule that matters — the
/// manifest is revalidated, everything else is pinned — is a pure function of the path.
fn cache_control_for(path: &str) -> &'static str {
    if is_manifest(path) {
        MANIFEST_MAX_AGE
    } else {
        IMMUTABLE_MAX_AGE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_is_recognised_under_the_build_prefix() {
        assert!(is_manifest("build/manifest.json"));
    }

    #[test]
    fn a_hashed_asset_is_not_mistaken_for_the_manifest() {
        assert!(!is_manifest("build/assets/app-D1gfF-jS.js"));
        assert!(!is_manifest("build/assets/manifest.json.js"));
        // Only the top-level map is special; a nested file of the same name is an asset.
        assert!(!is_manifest("build/assets/manifest.json"));
        // And a bare `manifest.json` outside the build tree is not this route's concern.
        assert!(!is_manifest("manifest.json"));
    }

    #[test]
    fn a_hashed_asset_is_pinned_and_the_manifest_is_not() {
        // The whole point: a name carrying a content hash can be cached forever, the map that
        // translates names to hashes cannot. Getting this backwards breaks deploys silently.
        assert_eq!(
            cache_control_for("build/assets/app-D1gfF-jS.js"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(cache_control_for("build/manifest.json"), "no-cache");
    }

    #[test]
    fn root_static_allowlist_accepts_only_known_files() {
        assert!(is_allowed_root_static("favicon.ico"));
        assert!(is_allowed_root_static("favicon.svg"));
        assert!(is_allowed_root_static("apple-touch-icon.png"));
        assert!(is_allowed_root_static("site.webmanifest"));
        assert!(is_allowed_root_static("robots.txt"));
        assert!(!is_allowed_root_static(".env"));
        assert!(!is_allowed_root_static("index.html"));
        assert!(!is_allowed_root_static("build/manifest.json"));
    }

    #[test]
    fn static_content_types_match_extensions() {
        assert_eq!(
            content_type_for_static("site.webmanifest"),
            Some("application/manifest+json")
        );
        assert_eq!(content_type_for_static("robots.txt"), Some("text/plain; charset=utf-8"));
        assert_eq!(content_type_for_static("favicon.svg"), Some("image/svg+xml"));
        assert_eq!(content_type_for_static("favicon.ico"), Some("image/x-icon"));
        assert_eq!(content_type_for_static("brand/logo-mark.png"), Some("image/png"));
        assert_eq!(content_type_for_static("brand/unknown.bin"), None);
    }
}
