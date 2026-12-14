//! Reading a request body.
//!
//! The framework's `Request` keeps the body private and offers `load_input` for JSON and
//! forms. The S3 surface needs the raw bytes, so it goes through `into_http`, which hands
//! back an `http::Request` whose body can be collected. Doing it in one place keeps every
//! caller from inventing its own way to get at the body — and from accidentally reading it
//! twice, which a consumed body makes impossible.

use laravel::http::Request;

/// Reads the whole body.
///
/// The ceiling is the framework's `LimitBody`, which is why the S3 routes raise it: a single
/// PUT may be up to `MAX_REQUEST_BODY_BYTES`.
pub async fn read_body(request: Request) -> Result<Vec<u8>, String> {
    read_body_bytes(request).await.map(Vec::from)
}

/// Share the collected allocation across S3 chunks and Telegram retries.
pub async fn read_body_bytes(request: Request) -> Result<bytes::Bytes, String> {
    let http_request = request.into_http();

    axum::body::to_bytes(http_request.into_body(), usize::MAX)
        .await
        .map_err(|e| e.to_string())
}

/// Reads the whole body from a borrowed request.
///
/// Requires ownership internally, so the caller must hold the request by value. This exists
/// so a handler that already has `Request` does not have to thread it through by hand.
pub async fn read_body_ref(request: &mut Request) -> Result<Vec<u8>, String> {
    let placeholder = Request::from_http(
        http::Request::builder()
            .uri("/")
            .body(axum::body::Body::empty())
            .map_err(|e| e.to_string())?,
    );

    let owned = std::mem::replace(request, placeholder);
    read_body(owned).await
}
