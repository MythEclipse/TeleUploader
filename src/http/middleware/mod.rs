//! Middleware the routes share.

pub mod auth;
pub mod handle_inertia_requests;
pub mod no_store;
pub mod rate_limit;

pub use handle_inertia_requests::HandleInertiaRequests;
