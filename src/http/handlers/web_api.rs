//! The `/api/v1` catch-all route.
//!
//! A thin adapter: the router hands over the request and [`crate::http::web_api::dispatch`]
//! owns path parsing, tenant resolution, and the ordering that keeps the object catch-all
//! from shadowing the specific branches.

use laravel::http::{Request, Response};

use crate::http::web_api;

/// Every `/api/v1` request.
pub async fn dispatch(request: Request) -> Response {
    web_api::dispatch(request).await
}
