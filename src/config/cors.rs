//! Cross-origin policy.
//!
//! The S3 surface answers its own preflights with XML CORS headers, so this only has to
//! cover the dashboard API. TeleUploader's Hono app replied `Access-Control-Allow-Origin: *`
//! to every non-S3 `OPTIONS`, and the browser client is served from the same origin, so
//! keeping `api/*` permissive preserves the existing wire behaviour.

use laravel::config;
use laravel::config::cors::{Allowed, Cors};

#[config::section]
fn cors() -> Cors {
    Cors {
        paths: vec!["api/*".to_owned()],
        methods: Allowed::Any,
        origins: Allowed::Any,
        origin_patterns: Vec::new(),
        headers: Allowed::Any,
        exposed_headers: Vec::new(),
        max_age: None,
        credentials: false,
    }
}
