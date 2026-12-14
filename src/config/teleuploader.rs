//! The application's own settings, read from the environment.
//!
//! Every field mirrors a variable `apps/api/src/env.ts` read. The parsing rules are the
//! same ones that module enforced, because they are load-bearing:
//!
//! * `PORT` defaults to 4000 when absent, but a present-and-invalid value is a startup
//!   failure rather than a silent fallback.
//! * `TELEGRAM_CHUNK_SIZE_BYTES` may not exceed 20 MB. `getFile` cannot download a larger
//!   document, so a bigger chunk makes every stored part undownloadable.
//! * `S3_ACCESS_KEY` without `S3_SECRET_KEY` is refused: an empty secret would let the
//!   HMAC comparison "succeed" for anyone.
//! * `STATELESS_LINK_MAX_BYTES` is clamped to twice the chunk limit, which bounds how many
//!   part ids the signed token can carry.

use laravel::config::{Env, Section};
use thiserror::Error;

/// The largest Telegram document the Bot API will hand back through `getFile`.
pub const TELEGRAM_CHUNK_SIZE_MAX_BYTES: u64 = 19 * 1024 * 1024;

/// A configuration problem that must stop the process.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{0}")]
    Invalid(String),
}

/// Settings every part of the application may read.
#[derive(Debug, Clone)]
pub struct TeleUploaderConfig {
    /// Version reported by `/health`.
    pub app_version: String,
    /// Bot tokens from `BOT_TOKENS`, or `BOT_TOKEN` plus `ADDITIONAL_BOT_TOKENS`.
    pub bot_tokens: Vec<String>,
    /// Per-bot concurrency for Telegram API calls.
    pub telegram_bot_concurrency: usize,
    /// The chat every uploaded file is stored in.
    pub storage_chat_id: i64,
    /// Public origin, used for OAuth callbacks and share links.
    pub base_url: String,
    pub database_url: String,
    // No `port` here: the listen port is owned by the framework's `server` section
    // (config/server.rs), which is what the HTTP kernel reads. A copy in this struct was
    // dead configuration — it parsed PORT, validated it, and nothing ever bound it, so the
    // server listened on the framework default while the deploy probed the configured one.
    pub node_env: String,
    pub log_level: String,
    pub rate_limit_window_ms: u64,
    pub rate_limit_max_requests: u64,
    pub trust_proxy: bool,
    pub batch_max_items: usize,
    pub batch_max_size_bytes: u64,
    pub max_request_body_bytes: u64,
    pub telegram_chunk_size_bytes: u64,
    pub compress_chunked_uploads: bool,
    pub chunk_compression_min_size_bytes: u64,
    /// Files at or below this size get a self-contained link and no database row. 0 disables.
    pub stateless_link_max_bytes: u64,
    /// HMAC key for stateless links.
    pub stateless_link_secret: String,
    pub admin_api_token: String,
    pub session_cookie_name: String,
    pub session_max_age_ms: u64,
    pub bootstrap_admin_id: String,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub google_redirect_uri: String,
    pub s3_access_key: String,
    pub s3_secret_key: String,
    pub s3_default_region: String,
    pub proxy_s3_get: bool,
    pub s3_vhost_domains: Vec<String>,
    /// The name the shell and the document title render.
    pub app_name: String,
}

impl TeleUploaderConfig {
    /// Whether Google sign-in is configured. Both halves are required: an id without a
    /// secret can start a flow but cannot exchange the code.
    pub fn is_google_auth_configured(&self) -> bool {
        !self.google_client_id.is_empty() && !self.google_client_secret.is_empty()
    }

    /// Whether any authentication mechanism is enabled.
    pub fn is_auth_enabled(&self) -> bool {
        !self.admin_api_token.is_empty() || self.is_google_auth_configured()
    }

    /// Reads every setting, applying the validation the TypeScript module performed.
    pub fn from_env(env: &Env) -> Result<Self, ConfigError> {
        let get = |key: &str| env.get::<String>(key);
        Self::from_lookup(get)
    }

    /// The same parsing over an arbitrary lookup, so tests can build a config without a
    /// process-wide environment.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let raw = |key: &str| get(key).map(|v| v.trim().trim_matches('"').trim_matches('\'').to_owned());
        let non_empty = |key: &str| raw(key).filter(|v| !v.is_empty());

        let required = |key: &str| -> Result<String, ConfigError> {
            non_empty(key).ok_or_else(|| ConfigError::Invalid(format!("Missing environment variable: {key}")))
        };

        let parse_number = |key: &str, fallback: u64| -> u64 {
            non_empty(key)
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(fallback)
        };

        let parse_tokens = |value: &str| -> Vec<String> {
            value
                .split(',')
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .collect()
        };

        let parse_domains = |value: &str| -> Vec<String> {
            parse_tokens(value)
                .into_iter()
                .map(|domain| {
                    let without_scheme = domain
                        .strip_prefix("https://")
                        .or_else(|| domain.strip_prefix("http://"))
                        .unwrap_or(&domain);
                    without_scheme.split('/').next().unwrap_or_default().to_lowercase()
                })
                .filter(|d| !d.is_empty())
                .collect()
        };

        let bot_tokens_raw = non_empty("BOT_TOKENS").unwrap_or_else(|| {
            let legacy: Vec<String> = ["BOT_TOKEN", "ADDITIONAL_BOT_TOKENS"]
                .iter()
                .filter_map(|key| non_empty(key))
                .collect();
            legacy.join(",")
        });

        let storage_chat_id: i64 = required("STORAGE_CHANNEL_ID")?
            .parse()
            .map_err(|_| ConfigError::Invalid("STORAGE_CHANNEL_ID must be an integer".to_owned()))?;
        let base_url = required("BASE_URL")?;
        let database_url = required("DATABASE_URL")?;

        // PORT is still validated here so an invalid value refuses to start with a message
        // naming the variable, rather than being silently ignored and leaving the server on
        // a port nobody chose. The value itself is applied by config/server.rs, which is
        // what actually binds.
        if let Some(value) = non_empty("PORT") {
            value
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| ConfigError::Invalid(format!("PORT must be a positive integer, got {value:?}")))?;
        }

        // S3 credentials: an access key without a secret is a security hole, not a default.
        let s3_access_key_explicit = non_empty("S3_ACCESS_KEY").is_some();
        let s3_secret_key_explicit = non_empty("S3_SECRET_KEY").is_some();
        if s3_access_key_explicit && !s3_secret_key_explicit {
            return Err(ConfigError::Invalid(
                "S3_ACCESS_KEY requires S3_SECRET_KEY to be set. Set S3_SECRET_KEY or unset S3_ACCESS_KEY.".to_owned(),
            ));
        }

        let telegram_chunk_size_bytes = parse_number("TELEGRAM_CHUNK_SIZE_BYTES", TELEGRAM_CHUNK_SIZE_MAX_BYTES);
        if telegram_chunk_size_bytes > TELEGRAM_CHUNK_SIZE_MAX_BYTES {
            return Err(ConfigError::Invalid(format!(
                "TELEGRAM_CHUNK_SIZE_BYTES={telegram_chunk_size_bytes} exceeds the maximum allowed chunk size \
                 {TELEGRAM_CHUNK_SIZE_MAX_BYTES} bytes. Telegram Bot API getFile cannot download files larger than \
                 20 MB, so every stored part would be undownloadable."
            )));
        }

        let stateless_link_max_bytes =
            parse_number("STATELESS_LINK_MAX_BYTES", 30 * 1024 * 1024).min(TELEGRAM_CHUNK_SIZE_MAX_BYTES * 2);

        let bot_tokens = parse_tokens(&bot_tokens_raw);

        // Default signing key derives from the bot tokens: a file_id can only be resolved by
        // the bot that created it, so the URL already dies when that bot leaves the pool.
        let stateless_link_secret = non_empty("STATELESS_LINK_SECRET")
            .unwrap_or_else(|| format!("teleuploader-stateless-link-v1:{}", bot_tokens.join(",")));

        let google_redirect_uri = non_empty("GOOGLE_REDIRECT_URI")
            .unwrap_or_else(|| format!("{}/api/v1/auth/google/callback", base_url.trim_end_matches('/')));

        let session_max_age_ms = parse_number("SESSION_COOKIE_MAX_AGE_SECONDS", 86_400) * 1000;

        let s3_vhost_domains = parse_domains(
            &non_empty("S3_VHOST_DOMAINS")
                .unwrap_or_else(|| "upload.asepharyana.my.id,asepharyana.web.id,upload.asepharyana.web.id".to_owned()),
        );

        Ok(Self {
            app_version: non_empty("APP_VERSION").unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned()),
            bot_tokens,
            telegram_bot_concurrency: parse_number("TELEGRAM_BOT_CONCURRENCY", 1) as usize,
            storage_chat_id,
            base_url,
            database_url,
            node_env: non_empty("NODE_ENV").unwrap_or_else(|| "development".to_owned()),
            log_level: non_empty("LOG_LEVEL").unwrap_or_else(|| "info".to_owned()),
            rate_limit_window_ms: parse_number("RATE_LIMIT_WINDOW_MS", 60_000),
            rate_limit_max_requests: parse_number("RATE_LIMIT_MAX_REQUESTS", 150),
            trust_proxy: raw("TRUST_PROXY").as_deref() == Some("true"),
            batch_max_items: parse_number("BATCH_MAX_ITEMS", 20) as usize,
            batch_max_size_bytes: parse_number("BATCH_MAX_SIZE_BYTES", 500 * 1024 * 1024),
            max_request_body_bytes: parse_number("MAX_REQUEST_BODY_BYTES", 2 * 1024 * 1024 * 1024),
            telegram_chunk_size_bytes,
            compress_chunked_uploads: raw("COMPRESS_CHUNKED_UPLOADS").as_deref() != Some("false"),
            chunk_compression_min_size_bytes: parse_number("CHUNK_COMPRESSION_MIN_SIZE_BYTES", 4096),
            stateless_link_max_bytes,
            stateless_link_secret,
            admin_api_token: non_empty("ADMIN_API_TOKEN").unwrap_or_default(),
            session_cookie_name: non_empty("SESSION_COOKIE_NAME").unwrap_or_else(|| "tu_session".to_owned()),
            session_max_age_ms,
            bootstrap_admin_id: non_empty("BOOTSTRAP_ADMIN_ID").unwrap_or_else(|| "bootstrap-admin".to_owned()),
            google_client_id: non_empty("GOOGLE_CLIENT_ID").unwrap_or_default(),
            google_client_secret: non_empty("GOOGLE_CLIENT_SECRET").unwrap_or_default(),
            google_redirect_uri,
            s3_access_key: non_empty("S3_ACCESS_KEY").unwrap_or_else(|| "filedrop-admin".to_owned()),
            s3_secret_key: non_empty("S3_SECRET_KEY").unwrap_or_default(),
            s3_default_region: non_empty("S3_DEFAULT_REGION").unwrap_or_else(|| "us-east-1".to_owned()),
            proxy_s3_get: raw("PROXY_S3_GET").as_deref() != Some("false"),
            s3_vhost_domains,
            app_name: non_empty("APP_NAME").unwrap_or_else(|| "TeleUploader".to_owned()),
        })
    }
}

fn load_section(env: &Env) -> Option<TeleUploaderConfig> {
    Some(TeleUploaderConfig::from_env(env).expect("invalid TeleUploader configuration"))
}

/// The config as a framework section, so handlers may take `Section<TeleUploaderSection>`.
#[derive(Clone, Section)]
pub struct TeleUploaderSection {
    #[env(with = load_section)]
    pub config: Option<TeleUploaderConfig>,
}
