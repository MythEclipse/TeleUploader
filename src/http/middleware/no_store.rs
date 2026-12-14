//! `Cache-Control: no-store` for authenticated responses.
//!
//! Every dashboard response is per-caller, so a shared cache storing one would serve it to
//! the next person. The S3 surface is excluded — an object GET is cacheable by design, and
//! its own headers say so.

use laravel::http::{Next, Response, middleware};
use laravel::prelude::*;

#[middleware]
pub async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("no-store"),
    );
    response
}
