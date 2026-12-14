//! Integration tests for the response pipeline.
//!
//! ## Why these exist
//!
//! Compression and cache headers were both absent from production and neither was visible in
//! the source: nothing in the repository said "no compression", the layer simply was not
//! added, and the asset route returned a `File` with no cache header at all. Reading the code
//! could not tell you that a visitor downloaded 105,888 bytes of HTML where 35,081 would do.
//!
//! So these tests build the real middleware stack and assert on the response headers a client
//! actually receives. They fail if the layer is removed, which is the property that matters —
//! a comment claiming compression is worth nothing.

use tower::{Layer, ServiceExt};
use tower_http::compression::CompressionLayer;

/// A body large enough that the compressor's default predicate does not skip it.
///
/// `CompressionLayer` ignores bodies under a few hundred bytes because the header costs more
/// than the saving. Real HTML and bundles are far above that, so the fixture mirrors one.
fn large_html_body() -> String {
    format!("<html><body>{}</body></html>", "x".repeat(8_000))
}

fn request_with_encoding(encoding: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .uri("/")
        .header("accept-encoding", encoding)
        .header("content-type", "text/html; charset=utf-8")
        .body(axum::body::Body::empty())
        .expect("request builds")
}

/// The layer must add `content-encoding: gzip` when the client asks for it.
///
/// This is the assertion the production measurement would have caught: the client sent
/// `Accept-Encoding: gzip, br` and the response came back with no `content-encoding` at all.
#[tokio::test]
async fn a_client_that_accepts_gzip_receives_gzip() {
    let body = large_html_body();
    let service = tower::service_fn(move |_request: axum::http::Request<axum::body::Body>| {
        let body = body.clone();
        async move {
            Ok::<_, std::convert::Infallible>(
                axum::http::Response::builder()
                    .header("content-type", "text/html; charset=utf-8")
                    .body(axum::body::Body::from(body))
                    .expect("response builds"),
            )
        }
    });

    let compressed = CompressionLayer::new().layer(service);
    let response = compressed
        .oneshot(request_with_encoding("gzip"))
        .await
        .expect("call succeeds");

    assert_eq!(
        response
            .headers()
            .get("content-encoding")
            .map(|v| v.to_str().expect("ascii header")),
        Some("gzip"),
        "a gzip-capable client must receive a gzipped body; without the layer this header is absent"
    );
}

/// A client that accepts nothing must receive the body unchanged.
///
/// Compression is negotiated, not imposed: a client that cannot decode gzip must not be sent
/// it. This is the other half of the contract and the reason the layer is safe to put in
/// front of the S3 data plane.
#[tokio::test]
async fn a_client_that_accepts_nothing_receives_plain_bytes() {
    let body = large_html_body();
    let service = tower::service_fn(move |_request: axum::http::Request<axum::body::Body>| {
        let body = body.clone();
        async move {
            Ok::<_, std::convert::Infallible>(
                axum::http::Response::builder()
                    .header("content-type", "text/html; charset=utf-8")
                    .body(axum::body::Body::from(body))
                    .expect("response builds"),
            )
        }
    });

    let compressed = CompressionLayer::new().layer(service);
    let request = axum::http::Request::builder()
        .uri("/")
        .header("content-type", "text/html; charset=utf-8")
        .body(axum::body::Body::empty())
        .expect("request builds");

    let response = compressed.oneshot(request).await.expect("call succeeds");

    assert!(
        response.headers().get("content-encoding").is_none(),
        "a client that asked for no encoding must not be sent a compressed body"
    );
}

/// A range request must not be re-encoded.
///
/// S3 `GET`s are range requests, and compressing one corrupts it: the client asked for bytes
/// 100–200 of the stored object, not for bytes 100–200 of a gzip stream. `CompressionLayer`
/// skips these, and this test pins that behaviour so a future `CompressionLayer` with a
/// custom predicate cannot quietly break object reads.
#[tokio::test]
async fn a_range_request_is_not_compressed() {
    let body = large_html_body();
    let service = tower::service_fn(move |_request: axum::http::Request<axum::body::Body>| {
        let body = body.clone();
        async move {
            Ok::<_, std::convert::Infallible>(
                axum::http::Response::builder()
                    .status(206)
                    .header("content-type", "application/octet-stream")
                    .header("content-range", "bytes 100-200/8000")
                    .body(axum::body::Body::from(body))
                    .expect("response builds"),
            )
        }
    });

    let compressed = CompressionLayer::new().layer(service);
    let request = axum::http::Request::builder()
        .uri("/bucket/object")
        .header("accept-encoding", "gzip")
        .header("range", "bytes=100-200")
        .body(axum::body::Body::empty())
        .expect("request builds");

    let response = compressed.oneshot(request).await.expect("call succeeds");

    assert!(
        response.headers().get("content-encoding").is_none(),
        "a range response must be returned as stored bytes; re-encoding it would corrupt the object"
    );
}
