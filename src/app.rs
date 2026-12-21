use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::inertia;
use laravel::prelude::*;
use std::time::Duration;

use crate::config::TeleUploaderConfig;
use crate::http::middleware::{HandleInertiaRequests, record_request_metrics};
use crate::routes;
use crate::services::telegram::BotPool;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_services(|services| {
            let config = services
                .config()
                .section::<crate::config::teleuploader::TeleUploaderSection>()
                .config
                .clone()
                .expect("TeleUploaderSection must load TeleUploaderConfig");

            let pool = BotPool::new(
                config.bot_tokens.clone(),
                config.telegram_bot_concurrency,
                config.storage_chat_id,
            );

            services.instance(config);
            // The container holds the CONCRETE BotPool, because that is what a handler's
            // `Inject<BotPool>` resolves — a container holding only an `Arc<BotPool>` answers
            // "there's no BotPool service" for every request. The pool is shared internally
            // by Arc where the S3 path needs to clone it into a stream.
            services.instance(pool);
        })
        .with_routing(|routing, config| {
            // THREE GROUPS, AND THE THIRD IS LOAD-BEARING.
            //
            // `web` runs PreventRequestForgery, which rejects any non-GET request without a
            // CSRF token. Every S3 write is a non-GET request carrying a signature instead of
            // a token, so with S3 in the `web` group CreateBucket, PutObject, DeleteObject and
            // the whole multipart flow were answered with the framework's 403 HTML page while
            // GETs worked — which is exactly how it presented: reads fine, writes forbidden.
            //
            // `routes()` registers with NO middleware group, which is what S3 needs: it is
            // authenticated by SigV4, a stronger and non-forgeable proof of intent than a CSRF
            // token, and there is no browser session for CSRF to protect. It also keeps the
            // session middleware and its cookie handling off the data plane entirely.
            //
            // Order still matters: `web` is registered first so its specific routes are
            // matched before the S3 catch-all, and the S3 group is last.
            //
            // The public uploader's body ceiling is read here, from the same section the
            // handler reads, so the route's pre-body limit and the handler's own check cannot
            // disagree — one authority, one number.
            let max_request_body_bytes = config
                .section::<crate::config::teleuploader::TeleUploaderSection>()
                .config
                .clone()
                .expect("TeleUploaderSection must load TeleUploaderConfig")
                .max_request_body_bytes;

            routing
                .web(routes::web::routes)
                .api(move |route| routes::api::routes(route, max_request_body_bytes))
                .routes(routes::s3::routes)
                .health("/up");
        })
        .with_middleware(|middleware, config| {
            let cfg = config
                .section::<crate::config::teleuploader::TeleUploaderSection>()
                .config
                .clone()
                .expect("TeleUploaderSection must load TeleUploaderConfig");

            middleware.append(record_request_metrics);

            // Compression, on every response.
            //
            // Measured against production before this existed: no response carried a
            // `content-encoding` even when the client asked for one. The home page shipped
            // 105,888 bytes of HTML that gzip makes 35,081, the stylesheet 132,931 → 19,217,
            // and the entry bundle 417,288 → 131,978 — roughly 4x less data on a cold visit
            // for a change that costs one layer.
            //
            // `CompressionLayer` is the layer the framework documents for exactly this
            // (`middleware/pipeline.rs`). Its default predicate already skips what must not be
            // compressed: responses that are already encoded, tiny bodies where the header
            // costs more than it saves, and content types that are compressed by definition
            // (images, video, zip). It also skips range requests, which matters here because
            // S3 GETs are range requests and a re-encoded range would corrupt the object.
            //
            // It is appended to the GLOBAL group rather than `web`, so the asset route and the
            // S3 data plane get it too — the 417 KB bundle is the single largest thing a
            // visitor downloads.
            middleware.append(laravel::http::layer(tower_http::compression::CompressionLayer::new()));

            // Inertia, on the `web` group. This is what makes a page a server-rendered
            // component rather than a JSON fetch: the middleware shares the auth props every
            // page needs, answers an Inertia visit with a page object instead of a document,
            // and renders a framework error as the Error page.
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });

            middleware.trust_proxies(["127.0.0.1", "::1"]);

            if cfg.trust_proxy {
                // The service runs behind Caddy in production, which forwards the client
                // address in X-Forwarded-For. The rate limiter keys on the extracted IP.
                middleware.trust_proxies(["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]);
            }
        })
        .with_head(|head, config| {
            let section = config
                .section::<crate::config::teleuploader::TeleUploaderSection>()
                .config
                .as_ref();
            let app_name = section.map(|c| c.app_name.as_str()).unwrap_or("TeleUploader");
            let base_url = section.map(|c| c.base_url.as_str()).unwrap_or("");

            head.defaults(crate::http::head::default_head(app_name, base_url));
            head.errors(crate::http::head::error_head());
        })
        .with_ticks(|ticks, _| {
            // The rate-limit store and expired sessions are swept off the request path.
            ticks
                .every(Duration::from_secs(60), tick_housekeeping)
                .name("housekeeping")
                .when(|host| host.is_server());
        })
}

pub fn create() -> Application {
    configure().create()
}

/// Sweeps expired rate-limit entries, sessions, and abandoned OAuth states.
///
/// None of these are worth a request's latency, and leaving them behind is a slow leak: every
/// logout leaves an expired `sessions` row, every abandoned sign-in leaves an `oauth_states`
/// row, and better-auth leaves `auth_session` rows behind the same way. Each delete is an
/// indexed comparison on `expires_at`, and a failure is ignored — a missed sweep is harmless
/// and the next tick retries it.
async fn tick_housekeeping(_config: Inject<TeleUploaderConfig>) -> laravel::Result<()> {
    crate::http::middleware::rate_limit::sweep();

    let _ = laravel::db::query!("DELETE FROM sessions WHERE expires_at < (now() AT TIME ZONE 'UTC')")
        .statement()
        .await;

    let _ = laravel::db::query!("DELETE FROM oauth_states WHERE expires_at < (now() AT TIME ZONE 'UTC')")
        .statement()
        .await;

    let _ = laravel::db::query!("DELETE FROM auth_session WHERE expires_at < (now() AT TIME ZONE 'UTC')")
        .statement()
        .await;

    Ok(())
}
