//! The `api` route group.
//!
//! This holds the machine-facing endpoints only: the OAuth flow and the session
//! inspection. The dashboard is not here — its pages render through Inertia in
//! `routes/web.rs`, so there is no JSON API for a browser to call.
//!
//! The `api` group runs no CSRF protection, which is correct for a caller that carries a
//! token rather than a session cookie.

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

    // There is no dashboard JSON API. The pages are rendered by `routes/web.rs`, and the
    // only remaining `/api/v1` routes are the ones the OAuth flow and a scripted client
    // need: the sign-in halves and the session inspection.
    //
    // `/api/v1/files/public` is gone with the SPA — the public listing is a page prop now.
}
