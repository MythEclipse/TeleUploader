use laravel::http::{Response, header};
use laravel::prelude::*;

/// `GET /metrics`: process counters in Prometheus text exposition format. Read-only, no auth.
pub async fn show() -> Response {
    let mut response = crate::metrics::render().into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );

    response
}
