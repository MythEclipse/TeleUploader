use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use std::time::Duration;

use crate::config::TeleUploaderConfig;
use crate::routes;
use crate::services::telegram::BotPool;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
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
        .with_routing(|routing, _| {
            routing.web(routes::web::routes).api(routes::api::routes).health("/up");
        })
        .with_middleware(|middleware, config| {
            let cfg = config
                .section::<crate::config::teleuploader::TeleUploaderSection>()
                .config
                .clone()
                .expect("TeleUploaderSection must load TeleUploaderConfig");

            middleware.trust_proxies(["127.0.0.1", "::1"]);

            if cfg.trust_proxy {
                // The service runs behind Caddy in production, which forwards the client
                // address in X-Forwarded-For. The rate limiter keys on the extracted IP.
                middleware.trust_proxies(["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]);
            }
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

/// Sweeps expired rate-limit entries and dead sessions.
///
/// Both are bounded stores that would otherwise grow with traffic, and neither is worth a
/// request's latency.
async fn tick_housekeeping(_config: Inject<TeleUploaderConfig>) -> laravel::Result<()> {
    crate::http::middleware::rate_limit::sweep();
    Ok(())
}
