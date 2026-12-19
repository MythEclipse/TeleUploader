//! Branding assets, static routes, and SSR SEO metadata tests.
//!
//! These tests run without PostgreSQL so they verify the full branding and SEO
//! contract directly in `cargo test`.

use std::path::Path;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel::view::Html;

fn test_app_builder() -> ApplicationBuilder {
    Application::configure().with_envs([
        ("STORAGE_CHANNEL_ID", "-1001234567890"),
        ("BASE_URL", "http://localhost:4000"),
        ("DATABASE_URL", "postgres://localhost/teleuploader_test"),
    ])
}

fn public_path(rel: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("public").join(rel)
}

fn png_dimensions(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    assert!(bytes.len() >= 24, "{} is too small to be a valid PNG", path.display());
    assert_eq!(
        &bytes[0..8],
        b"\x89PNG\r\n\x1a\n",
        "{} does not have a valid PNG signature",
        path.display()
    );
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width, height)
}

#[test]
fn brand_assets_exist_with_expected_formats_and_dimensions() {
    let pngs: &[(&str, u32, u32)] = &[
        ("brand/logo-mark.png", 256, 256),
        ("brand/favicon-32x32.png", 32, 32),
        ("brand/icon-192.png", 192, 192),
        ("brand/icon-512.png", 512, 512),
        ("brand/hero-relay.png", 512, 512),
        ("brand/empty-vault.png", 256, 256),
        ("brand/error-signal.png", 256, 256),
        ("brand/og-image.png", 1200, 630),
        ("apple-touch-icon.png", 180, 180),
    ];

    for (rel, expected_w, expected_h) in pngs {
        let path = public_path(rel);
        assert!(path.is_file(), "missing asset: {}", path.display());
        let (w, h) = png_dimensions(&path);
        assert_eq!(
            (w, h),
            (*expected_w, *expected_h),
            "unexpected dimensions for {rel}: got {w}x{h}, expected {expected_w}x{expected_h}"
        );
    }

    let svg = std::fs::read_to_string(public_path("favicon.svg")).expect("favicon.svg is readable");
    assert!(
        svg.contains("crispEdges"),
        "favicon.svg must use shape-rendering=\"crispEdges\" for sharp pixel art"
    );

    let ico = std::fs::read(public_path("favicon.ico")).expect("favicon.ico is readable");
    assert!(ico.len() > 4, "favicon.ico is unexpectedly empty");
    assert_eq!(
        &ico[0..4],
        b"\x00\x00\x01\x00",
        "favicon.ico must start with the ICO header"
    );

    let manifest_raw = std::fs::read_to_string(public_path("site.webmanifest")).expect("site.webmanifest is readable");
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).expect("site.webmanifest must be valid JSON");
    assert_eq!(manifest["name"], "TeleUploader");
    let icons = manifest["icons"].as_array().expect("manifest must have icons array");
    assert!(icons.len() >= 2, "manifest must declare 192 and 512 icons");

    let robots = std::fs::read_to_string(public_path("robots.txt")).expect("robots.txt is readable");
    assert!(robots.contains("Disallow: /app/"), "robots.txt must disallow /app/");
}

#[tokio::test]
async fn branding_assets_are_served_before_s3_catch_all() {
    let app = test_app_builder()
        .with_routing(|routing, _| {
            routing.routes(app::routes::s3::routes);
        })
        .create();

    let cases: &[(&str, &str)] = &[
        ("/brand/logo-mark.png", "image/png"),
        ("/brand/og-image.png", "image/png"),
        ("/favicon.svg", "image/svg+xml"),
        ("/favicon.ico", "image/x-icon"),
        ("/apple-touch-icon.png", "image/png"),
        ("/site.webmanifest", "application/manifest+json"),
        ("/robots.txt", "text/plain"),
    ];

    for (uri, expected_ct) in cases {
        let response = app.get(uri).await;
        response.assert_ok();
        let ct = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(
            ct.contains(expected_ct),
            "{uri} returned content-type {ct:?}, expected to contain {expected_ct:?}"
        );
        assert!(
            response.headers().get("cache-control").is_some(),
            "{uri} must include a cache-control header"
        );
    }

    app.get("/brand/../Cargo.toml").await.assert_not_found();
}

#[tokio::test]
async fn seo_head_metadata_renders_for_public_and_private_routes() {
    let app = test_app_builder()
        .with_head(|head, _| {
            head.defaults(app::http::head::default_head(
                "TeleUploader",
                "https://files.example.com",
            ));
            head.errors(app::http::head::error_head());
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route
                    .get("/", || async {
                        let rendered = laravel::head::render().expect("head renders");
                        Html::raw(format!(
                            "<!DOCTYPE html><html><head>{}</head><body></body></html>",
                            rendered.as_str()
                        ))
                    })
                    .with_head(app::http::head::home_head());

                route
                    .get("/upload", || async {
                        let rendered = laravel::head::render().expect("head renders");
                        Html::raw(format!(
                            "<!DOCTYPE html><html><head>{}</head><body></body></html>",
                            rendered.as_str()
                        ))
                    })
                    .with_head(app::http::head::upload_head());

                route
                    .get("/app/login", || async {
                        let rendered = laravel::head::render().expect("head renders");
                        Html::raw(format!(
                            "<!DOCTYPE html><html><head>{}</head><body></body></html>",
                            rendered.as_str()
                        ))
                    })
                    .with_head(app::http::head::login_head());
            });
        })
        .create();

    app.get("/")
        .await
        .assert_ok()
        .assert_head()
        .title("Shared Files · TeleUploader")
        .has("description")
        .has("canonical")
        .has("robots")
        .has("og:title")
        .has("og:description")
        .has("og:image")
        .has("og:site_name")
        .has("twitter:card")
        .has("manifest")
        .has("icon")
        .has("apple-touch-icon")
        .has("theme-color");

    let home_body = app.get("/").await.text().to_owned();
    assert!(
        home_body.contains("application/ld+json") && home_body.contains("WebApplication"),
        "home head must include WebApplication JSON-LD schema"
    );

    let login_body = app.get("/app/login").await.text().to_owned();
    assert!(
        login_body.contains("noindex, nofollow"),
        "login page must be hidden from search robots"
    );
}
