//! The S3 catch-all route.
//!
//! A thin adapter: the router hands over the request and the container's services, and
//! [`crate::http::s3::handle_s3`] owns path parsing, authentication, and dispatch.
//!
//! The services arrive as `Inject` extractors, which is how the framework resolves a
//! container entry into a handler. Reading them from `request.extension()` — the first
//! attempt — always returned `None`, because nothing ever put them there.

use laravel::http::{Request, Response};
use laravel::prelude::Inject;

use crate::config::TeleUploaderConfig;
use crate::http::s3;
use crate::services::telegram::BotPool;

/// Every S3 request, whatever its method.
///
/// The router captures the whole path as `{*path}`; the handler re-reads it from the URI
/// because the S3 surface needs the undecoded form to verify the signature.
///
/// ## The build output is not here
///
/// `/{*path}` matches every path, which would otherwise capture `GET /build/assets/app-…`
/// and answer it as bucket `build`. `/build/{*path}` is registered before this catch-all
/// (`routes/s3.rs`) so the dashboard's assets reach `handlers::assets` instead.
pub async fn dispatch(config: Inject<TeleUploaderConfig>, pool: Inject<BotPool>, request: Request) -> Response {
    s3::handle_s3(config, pool, request, None).await
}
