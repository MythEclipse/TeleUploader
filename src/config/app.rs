//! Application identity: the URL the service is served at, and the encryption key.
//!
//! ## Why this section exists
//!
//! Two framework defaults collide with how this service has always been configured, and
//! both produced a `400` or a `500` on a server that was listening perfectly well.
//!
//! **`APP_URL`.** The framework's `TrustHosts` middleware rejects any request whose `Host`
//! is not `APP_URL` or a subdomain of it, with a bare `400 Bad Request` and no body detail.
//! This deployment sets `BASE_URL` — the TypeScript version read it, the systemd unit sets
//! it, and OAuth redirects and share links are built from it. So `BASE_URL` is honoured as
//! the fallback.
//!
//! **`APP_KEY`.** The default session driver is `Cookie`, and a cookie session encrypts its
//! payload, so every request resolves an encrypter and fails with `no application encryption
//! key has been specified` when `APP_KEY` is unset. This service does not use framework
//! sessions — it has its own opaque-token `sessions` table — but the middleware still runs.
//!
//! The key is therefore derived from `STATELESS_LINK_SECRET`, which every deployment already
//! has and which is already a server secret. It is HKDF-derived with a distinct info string,
//! so the session key and the link-signing key are independent: a weakness in one cannot be
//! leveraged against the other, and an operator still configures exactly one secret. An
//! explicit `APP_KEY` always wins.

use laravel::config::app::App;
use laravel::config::{self, Env};

/// The HKDF info string, distinct from the stateless-link derivation.
const APP_KEY_INFO: &[u8] = b"teleuploader-app-key-v1";

/// Derives a 32-byte `base64:` application key from the link secret.
///
/// Laravel's key format is `base64:<32 bytes, base64>`. HKDF-SHA256 is the same primitive
/// the stateless-link cipher uses with a different info string, so the two keys are
/// independent even though they share one configured secret.
fn derive_app_key(secret: &str) -> Option<String> {
    use base64::Engine as _;
    use hkdf::Hkdf;
    use sha2::Sha256;

    if secret.is_empty() {
        return None;
    }

    let hkdf = Hkdf::<Sha256>::new(Some(b"teleuploader-app-key"), secret.as_bytes());
    let mut key = [0u8; 32];
    hkdf.expand(APP_KEY_INFO, &mut key).ok()?;

    Some(format!(
        "base64:{}",
        base64::engine::general_purpose::STANDARD.encode(key)
    ))
}

#[config::section]
fn app(env: &Env) -> App {
    let mut app = App::from_env(env);

    // `APP_URL` wins when set: it is the framework's own name, and an operator reaching for
    // it is being explicit. `BASE_URL` is the compatibility path this deployment uses.
    if env.get::<String>("APP_URL").is_none()
        && let Some(base_url) = env.get::<String>("BASE_URL")
        && !base_url.trim().is_empty()
    {
        app.url = base_url.trim().trim_end_matches('/').to_owned();
    }

    // `APP_KEY` wins when set. Otherwise derive one, so an existing deployment does not need
    // a new mandatory variable before it can serve a single request.
    //
    // The secret is NOT read straight from STATELESS_LINK_SECRET: that variable is optional
    // and this deployment does not set it, so reading it directly left the key unset and
    // every request 500'd. TeleUploaderConfig already resolves the same fallback the link
    // signer uses (the bot tokens), so the derivation uses THAT value — one secret, one
    // resolution rule, and the session key and link key still come out independent because
    // the HKDF info strings differ.
    if app.key.is_none() {
        let secret = crate::config::TeleUploaderConfig::from_lookup(|key| env.get::<String>(key))
            .map(|config| config.stateless_link_secret)
            .unwrap_or_default();

        app.key = derive_app_key(&secret);
    }

    app
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn the_derived_key_is_laravel_shaped() {
        let key = derive_app_key("a-real-secret").expect("a non-empty secret derives a key");
        assert!(key.starts_with("base64:"), "key was {key}");

        let raw = base64::engine::general_purpose::STANDARD
            .decode(key.trim_start_matches("base64:"))
            .expect("the payload is valid base64");
        assert_eq!(raw.len(), 32, "AES-256 needs exactly 32 bytes");
    }

    #[test]
    fn different_secrets_derive_different_keys() {
        assert_ne!(derive_app_key("one"), derive_app_key("two"));
    }

    #[test]
    fn the_same_secret_is_stable() {
        // Stability matters: a key that changed per process would invalidate every session
        // and every signed cookie on each restart.
        assert_eq!(derive_app_key("stable"), derive_app_key("stable"));
    }

    #[test]
    fn an_empty_secret_derives_nothing() {
        assert_eq!(derive_app_key(""), None);
    }
}
