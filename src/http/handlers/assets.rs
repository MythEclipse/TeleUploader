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
//! once, `..` is refused before the join, and the resolved file must be a regular file —
//! so a crafted request cannot walk out of `public/build` and serve, say, the `.env`.

use laravel::http::{File, Request, Response};
use laravel::prelude::*;

use crate::support::paths::public_file_exists;

/// `GET /build/{*path}` — one file from the Vite build.
pub async fn build(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');

    // `public_file_exists` applies the traversal guards and resolves against the same
    // `public/` the framework's static server uses, so this accepts exactly the files that
    // would be servable if the catch-all were not in the way.
    if !public_file_exists(path) {
        return Response::new(StatusCode::NOT_FOUND);
    }

    File::new(laravel::config().app.public_path(path)).into_response()
}
