//! `/health` and `/api/health`.
//!
//! The TypeScript service answered two health endpoints: the framework's `/up` and an
//! application `/api/health` carrying the version, storage backend, and Telegram
//! readiness. Both are preserved, and the database is actually probed rather than
//! assumed — a health check that cannot fail is not a health check.

use laravel::db;
use laravel::http::{Json, Request, StatusCode};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::TeleUploaderConfig;
use crate::services::telegram::BotPool;

/// Milliseconds since the Unix epoch.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `/api/health` — the application's own readiness report.
///
/// `?verbose=true` adds the database and Telegram detail. The driver error is never
/// echoed: it can carry the DSN host and user, and this endpoint is public.
pub async fn health(
    config: Inject<TeleUploaderConfig>,
    pool: Inject<BotPool>,
    request: Request,
) -> (StatusCode, Json<Value>) {
    let verbose = request.header("x-health-verbose").is_some_and(|value| value == "true")
        || request.uri().query().is_some_and(|q| q.contains("verbose=true"));

    let database_ok = db::query!("SELECT 1").scalar::<i32>().await.is_ok();
    let bot_count = pool.size();

    let status = if database_ok { "healthy" } else { "degraded" };

    let mut body = json!({
        "status": status,
        "version": config.app_version,
        "timestamp": now_ms(),
    });

    if verbose {
        body["database"] = json!({ "connected": database_ok });
        body["storage"] = json!({
            "backend": "telegram",
            "chatId": config.storage_chat_id,
            "botCount": bot_count,
            "ready": bot_count > 0,
        });
        body["auth"] = json!({
            "enabled": config.is_auth_enabled(),
            "google": config.is_google_auth_configured(),
        });
    }

    if database_ok {
        (StatusCode::OK, Json(body))
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, Json(body))
    }
}
