//! The dashboard SPA.
//!
//! The React build is served from `WEB_DIST_PATH`. Two behaviours matter and both come from
//! `spa-controller.ts`:
//!
//! * a path under `/assets/` is a build artifact and must 404 when absent — falling back to
//!   `index.html` would hand the browser HTML under a `.js` URL, and the module would fail
//!   with a syntax error that names the wrong file;
//! * any other path is a client route, so `index.html` is served and the SPA's own router
//!   resolves it.
//!
//! With no `WEB_DIST_PATH` configured the dashboard is simply absent, which is the documented
//! headless deployment: the API and the S3 surface still work.

use laravel::http::{Request, Response, StatusCode};
use laravel::prelude::*;
use laravel::routing::Params;
use serde::Deserialize;

/// The `/assets/{*path}` route parameters.
#[derive(Debug, Deserialize)]
pub struct AssetRoute {
    pub path: String,
}

use crate::config::TeleUploaderConfig;

/// `GET /` — the dashboard entry point.
pub async fn index(config: Inject<TeleUploaderConfig>) -> Response {
    serve_index(&config).await
}

/// `GET /assets/{*path}` — a build artifact.
pub async fn asset(config: Inject<TeleUploaderConfig>, params: Params<AssetRoute>) -> Response {
    let path = &params.path;

    if config.web_dist_path.is_empty() {
        return Response::new((StatusCode::NOT_FOUND, "Not found"));
    }

    // Reject a traversal before touching the filesystem. A build artifact path is a plain
    // relative path; anything with `..` is an attempt to read outside the dist directory.
    if path.split('/').any(|segment| segment == ".." || segment == ".") {
        return Response::new((StatusCode::BAD_REQUEST, "Bad request"));
    }

    let file_path = std::path::Path::new(&config.web_dist_path).join("assets").join(path);

    match tokio::fs::read(&file_path).await {
        Ok(bytes) => {
            let content_type = mime_for_extension(&file_path);
            let mut response = Response::new((StatusCode::OK, bytes));
            response = response
                .with_header("content-type", content_type)
                // A hashed asset name is immutable; a non-hashed one still gets a short TTL
                // rather than none, so a redeploy is picked up.
                .with_header("cache-control", "public, max-age=3600");
            response
        }
        // An absent asset is a 404, never the SPA fallback.
        Err(_) => Response::new((StatusCode::NOT_FOUND, "Not found")),
    }
}

/// The SPA's history fallback, for a client route.
pub async fn fallback(config: Inject<TeleUploaderConfig>, _request: Request) -> Response {
    serve_index(&config).await
}

/// Reads and returns `index.html`.
async fn serve_index(config: &TeleUploaderConfig) -> Response {
    if config.web_dist_path.is_empty() {
        return Response::new((StatusCode::NOT_FOUND, "The dashboard is not built for this deployment."));
    }

    let index_path = std::path::Path::new(&config.web_dist_path).join("index.html");

    match tokio::fs::read(&index_path).await {
        Ok(bytes) => {
            let mut response = Response::new((StatusCode::OK, bytes));
            response = response
                .with_header("content-type", "text/html; charset=utf-8")
                // `index.html` must never be cached: it names the hashed asset bundle, and a
                // stale copy would load a bundle that no longer exists after a deploy.
                .with_header("cache-control", "no-cache, no-store, must-revalidate");
            response
        }
        Err(error) => Response::new((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Cannot read the dashboard build: {error}"),
        )),
    }
}

/// The content type for a build artifact.
///
/// Vite emits a small, fixed set of extensions, so a table is honest here; anything else is
/// served as bytes rather than guessed at.
fn mime_for_extension(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "map" => "application/json",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn build_artifacts_get_their_content_types() {
        assert_eq!(
            mime_for_extension(Path::new("app-abc123.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime_for_extension(Path::new("app.css")), "text/css; charset=utf-8");
        assert_eq!(mime_for_extension(Path::new("logo.svg")), "image/svg+xml");
        assert_eq!(mime_for_extension(Path::new("font.woff2")), "font/woff2");
        assert_eq!(mime_for_extension(Path::new("unknown.xyz")), "application/octet-stream");
    }
}
