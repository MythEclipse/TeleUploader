//! The `api` route group.
//!
//! Order is load-bearing and comes straight from `presentation/http/app.ts`. Hono matched in
//! registration order, and two orderings there are decisions rather than accidents:
//!
//! * `/api/v1/*` is one dispatcher, registered before the SPA fallback, so a dashboard path
//!   can never be answered with `index.html`.
//! * The S3 catch-all is registered from `web::routes` as the final route, so it cannot
//!   shadow anything.

use laravel::routing::Router;

use crate::http::handlers;

pub fn routes(route: &mut Router) {
    // NOTE: everything here is served under /api. The framework prefixes an `api` group,
    // so `route.get("/health", …)` is `/api/health`, NOT `/health`. The bare `/health`
    // that a monitor and the deploy probe use is registered in `web::routes`.

    // Google sign-in. Both halves are needed: the start mints the state/nonce/PKCE row and
    // the callback consumes it, so registering one without the other would leave a flow that
    // cannot complete.
    route.get("/v1/auth/google", handlers::auth::google_start);
    route.get("/v1/auth/google/callback", handlers::auth::google_callback);

    // Session inspection and logout.
    route.get("/v1/auth/session", handlers::auth::session);
    route.post("/v1/auth/logout", handlers::auth::logout);

    // The dashboard's JSON API. One dispatcher, for the reasons in `web_api`.
    route.any("/v1/{*path}", handlers::web_api::dispatch);
}
