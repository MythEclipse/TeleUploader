//! The S3 catch-all route.
//!
//! A thin adapter: it reads what the router gives it and hands the work to
//! [`crate::http::s3::handle_s3`], which owns path parsing, authentication, and dispatch. The
//! adapter exists so the route file names one function per surface, the way the framework's
//! own routes do.

use laravel::http::{Next, Request, Response};

use crate::http::s3;

/// Every S3 request, whatever its method.
///
/// The router captures the whole path as `{*path}`; the handler re-reads it from the URI
/// because the S3 surface needs the undecoded form to verify the signature.
pub async fn dispatch(request: Request) -> Response {
    s3::handle_s3(request, None).await
}

/// A route that is deliberately not registered: the virtual-hosted entry point.
///
/// Kept because a virtual-hosted request resolves its bucket from the `Host` header, and
/// that mapping lives in [`s3::handle_s3`]. Wiring it means resolving the bucket here from
/// the configured `S3_VHOST_DOMAINS`.
pub async fn dispatch_virtual_host(request: Request, _next: Next) -> Response {
    s3::handle_s3(request, None).await
}
