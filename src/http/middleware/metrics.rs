use std::time::Instant;

use laravel::http::{Next, Request, Response, middleware};

/// Counts every HTTP request (status class and duration) and writes one structured access log
/// line per request. Registered as global middleware in `src/app.rs`.
#[middleware]
pub async fn record_request_metrics(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let path = request.path().to_owned();

    let response = next.run(request).await;

    let elapsed = started.elapsed();
    let status = response.status().as_u16();
    crate::metrics::get().record_http(status, elapsed);
    tracing::info!(
        method = %method,
        path = %path,
        status,
        duration_ms = elapsed.as_millis() as u64,
        "request"
    );

    response
}
