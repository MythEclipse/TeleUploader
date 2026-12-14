//! The `api` route group.
//!
//! Order is load-bearing and comes straight from `presentation/http/app.ts`. Hono matched
//! in registration order, and the S3 catch-all was registered last so it could never
//! shadow a real route. The framework router prefers fixed paths over parameters, but the
//! registration order is kept anyway because it is the documented contract and a future
//! wildcard must not jump the queue.

use laravel::routing::Router;

use crate::http::handlers;

pub fn routes(route: &mut Router) {
    // Health first: a monitor must never pay for authentication.
    route.get("/health", handlers::health::health);

    // The S3 catch-all is registered from `web::routes` as the final route.
}
