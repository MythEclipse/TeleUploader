//! The `/api/v1` catch-all route.
//!
//! A thin adapter: the router hands over the request and the container's services, and
//! [`crate::http::web_api::dispatch`] owns path parsing, tenant resolution, and the ordering
//! that keeps the object catch-all from shadowing the specific branches.

use laravel::http::{Request, Response};
use laravel::prelude::Inject;

use crate::config::TeleUploaderConfig;
use crate::http::web_api;
use crate::services::telegram::BotPool;

/// Every `/api/v1` request.
pub async fn dispatch(config: Inject<TeleUploaderConfig>, pool: Inject<BotPool>, request: Request) -> Response {
    web_api::dispatch(config, pool, request).await
}
