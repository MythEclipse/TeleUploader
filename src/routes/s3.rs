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

use laravel::routing::Router;

use crate::http::handlers;

pub fn routes(route: &mut Router) {
    route.any("/{*path}", handlers::s3::dispatch);
}
