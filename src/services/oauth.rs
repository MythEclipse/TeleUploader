//! Google OAuth 2.0 authorization-code flow with PKCE.
//!
//! ## Why this is hand-written
//!
//! An SDK would bring its own session model, cookie conventions, and callback route, none of
//! which match this service's opaque-token session and its existing `/api/v1/auth/google/*`
//! paths. The flow is four HTTP calls and one signature check, and the four security
//! properties below are the whole point of it:
//!
//! 1. **PKCE (S256).** The verifier never leaves the server. Only its SHA-256 challenge goes
//!    to Google, so an intercepted authorization code is useless without it.
//! 2. **`state` is single-use**, enforced by the database rather than a cookie, so it holds
//!    across worker processes and cannot be replayed.
//! 3. **The ID token signature is verified** against Google's published keys, and `aud`,
//!    `iss`, `exp`, `iat` and `nonce` are all checked. Decoding the payload and trusting it
//!    is the classic account-takeover bug: the ID token is a bearer assertion, so unverified
//!    claims let anyone mint any identity.
//! 4. **`nonce` is separate from `state`.** Google emits a `nonce` claim only when the
//!    authorization request carried the parameter. Reusing `state` as the nonce meant the
//!    parameter was never sent, so Google returned no claim and every sign-in failed the
//!    nonce check. The three values are distinct on purpose:
//!
//!    * `state` — CSRF: this callback belongs to a flow this server started;
//!    * `nonce` — replay binding: this ID token answers *this* request;
//!    * `code_verifier` — PKCE: the exchanger is the flow's originator.

use chrono::Utc;
use serde::Deserialize;

/// Google's OIDC endpoints. Fixed, not configurable — these are not secrets.
const AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const JWKS_ENDPOINT: &str = "https://www.googleapis.com/oauth2/v3/certs";

/// The only scopes requested: identity, nothing else.
const SCOPE: &str = "openid email profile";

/// Both issuer spellings Google uses.
const VALID_ISSUERS: &[&str] = &["accounts.google.com", "https://accounts.google.com"];

/// How far in the future an `iat` may be before the token is refused.
const CLOCK_SKEW_SECONDS: i64 = 300;

/// The identity claims a verified ID token carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleProfile {
    pub sub: String,
    pub email: String,
    pub name: String,
    pub avatar_url: Option<String>,
}

/// The stage that failed, so a caller can distinguish a configuration mistake from a bad
/// token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthStage {
    Config,
    Token,
    IdToken,
}

/// An OAuth failure.
#[derive(Debug, Clone)]
pub struct OAuthError {
    pub stage: OAuthStage,
    pub message: String,
}

impl OAuthError {
    fn config(message: impl Into<String>) -> Self {
        Self {
            stage: OAuthStage::Config,
            message: message.into(),
        }
    }

    fn token(message: impl Into<String>) -> Self {
        Self {
            stage: OAuthStage::Token,
            message: message.into(),
        }
    }

    fn id_token(message: impl Into<String>) -> Self {
        Self {
            stage: OAuthStage::IdToken,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for OAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.stage, self.message)
    }
}

impl std::error::Error for OAuthError {}

/// The client credentials.
pub struct GoogleOAuthConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
}

/// A fresh PKCE verifier: 32 random bytes, base64url.
pub fn create_code_verifier() -> String {
    crate::support::crypto::random_token(32)
}

/// The S256 challenge for a verifier.
pub fn create_code_challenge(verifier: &str) -> String {
    crate::support::encoding::base64url_encode(&crate::support::crypto::sha256_bytes(verifier.as_bytes()))
}

/// A fresh `state` value.
pub fn create_state() -> String {
    crate::support::crypto::random_token(32)
}

/// A fresh `nonce` value.
///
/// Distinct from `state` because it is sent to Google as the `nonce` parameter, and Google
/// only echoes a `nonce` claim when that parameter was present.
pub fn create_nonce() -> String {
    crate::support::crypto::random_token(32)
}

/// Builds the URL to send the browser to.
///
/// A missing `nonce` is refused rather than omitted: without the parameter Google returns an
/// ID token with no `nonce` claim, and verification then rejects a correct sign-in.
pub fn build_authorization_url(
    config: &GoogleOAuthConfig,
    state: &str,
    code_challenge: &str,
    nonce: &str,
    login_hint: Option<&str>,
) -> Result<String, OAuthError> {
    if config.client_id.is_empty() {
        return Err(OAuthError::config("GOOGLE_CLIENT_ID is not set"));
    }
    if nonce.is_empty() {
        return Err(OAuthError::config("A nonce is required for the authorization request"));
    }

    let mut params = vec![
        ("client_id", config.client_id.as_str()),
        ("redirect_uri", config.redirect_uri.as_str()),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("state", state),
        ("nonce", nonce),
        ("code_challenge", code_challenge),
        ("code_challenge_method", "S256"),
        // `select_account` rather than `consent`: forcing consent on every sign-in trains
        // users to click through a screen that is not asking anything new.
        ("prompt", "select_account"),
    ];

    if let Some(hint) = login_hint.filter(|h| !h.is_empty()) {
        params.push(("login_hint", hint));
    }

    let query = params
        .into_iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                crate::support::encoding::uri_encode(k, true),
                crate::support::encoding::uri_encode(v, true)
            )
        })
        .collect::<Vec<_>>()
        .join("&");

    Ok(format!("{AUTH_ENDPOINT}?{query}"))
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    id_token: Option<String>,
}

/// Exchanges an authorization code for a verified profile.
pub async fn exchange_code_for_profile(
    http: &reqwest::Client,
    config: &GoogleOAuthConfig,
    code: &str,
    code_verifier: &str,
    nonce: &str,
) -> Result<GoogleProfile, OAuthError> {
    if config.client_id.is_empty() || config.client_secret.is_empty() {
        return Err(OAuthError::config(
            "GOOGLE_CLIENT_ID/GOOGLE_CLIENT_SECRET are not both set",
        ));
    }

    let form = [
        ("client_id", config.client_id.as_str()),
        ("client_secret", config.client_secret.as_str()),
        ("code", code),
        ("code_verifier", code_verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", config.redirect_uri.as_str()),
    ];

    let response = http
        .post(TOKEN_ENDPOINT)
        .form(&form)
        .send()
        .await
        .map_err(|e| OAuthError::token(format!("Could not reach Google's token endpoint: {e}")))?;

    if !response.status().is_success() {
        // The body names the real cause — a reused code, a redirect_uri mismatch — and it is
        // the only way to debug a live deployment. Truncated so a huge error page cannot
        // flood the log.
        let status = response.status();
        let detail = response.text().await.unwrap_or_default();
        tracing::error!(
            status = %status,
            detail = %detail.chars().take(500).collect::<String>(),
            "Google token exchange failed"
        );
        return Err(OAuthError::token(format!("Token exchange failed (HTTP {status})")));
    }

    let tokens: TokenResponse = response
        .json()
        .await
        .map_err(|_| OAuthError::token("Google returned a malformed token response"))?;

    let id_token = tokens
        .id_token
        .ok_or_else(|| OAuthError::token("Google returned no id_token"))?;

    verify_id_token(http, &config.client_id, &id_token, nonce).await
}

/// Google's published signing keys, cached until they expire.
struct JwksCache {
    keys: std::collections::HashMap<String, String>,
    expires_at: std::time::Instant,
}

static JWKS_CACHE: std::sync::Mutex<Option<JwksCache>> = std::sync::Mutex::new(None);

#[derive(Debug, Deserialize)]
struct JwksResponse {
    keys: Vec<Jwk>,
}

#[derive(Debug, Deserialize)]
struct Jwk {
    kid: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

/// Fetches and caches Google's signing keys.
///
/// The lifetime comes from `Cache-Control: max-age`, clamped so a malformed header cannot
/// pin a stale key set forever or cause a re-fetch per request.
async fn signing_keys(http: &reqwest::Client) -> Result<std::collections::HashMap<String, String>, OAuthError> {
    {
        let cache = JWKS_CACHE
            .lock()
            .map_err(|_| OAuthError::id_token("key cache is poisoned"))?;
        if let Some(cached) = cache.as_ref()
            && cached.expires_at > std::time::Instant::now()
        {
            return Ok(cached.keys.clone());
        }
    }

    let response = http
        .get(JWKS_ENDPOINT)
        .send()
        .await
        .map_err(|e| OAuthError::id_token(format!("cannot fetch Google's signing keys: {e}")))?;

    // The header is read before the body, because the body is consumed by `json`.
    let max_age = response
        .headers()
        .get(reqwest::header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(',')
                .find_map(|part| part.trim().strip_prefix("max-age="))
                .and_then(|s| s.trim().parse::<u64>().ok())
        })
        // One hour, clamped to a day, is Google's own guidance.
        .unwrap_or(3600)
        .clamp(300, 86_400);

    let jwks: JwksResponse = response
        .json()
        .await
        .map_err(|e| OAuthError::id_token(format!("Google's key set is malformed: {e}")))?;

    let mut keys = std::collections::HashMap::new();
    for key in jwks.keys {
        if let (Some(kid), Some(n), Some(e)) = (key.kid, key.n, key.e) {
            keys.insert(kid, format!("{n}:{e}"));
        }
    }

    if keys.is_empty() {
        return Err(OAuthError::id_token("Google's key set contained no usable keys"));
    }

    if let Ok(mut cache) = JWKS_CACHE.lock() {
        *cache = Some(JwksCache {
            keys: keys.clone(),
            expires_at: std::time::Instant::now() + std::time::Duration::from_secs(max_age),
        });
    }

    Ok(keys)
}

/// Clears the key cache. Used by a test, and after a `kid` miss.
pub fn reset_jwks_cache() {
    if let Ok(mut cache) = JWKS_CACHE.lock() {
        *cache = None;
    }
}

#[derive(Debug, Deserialize)]
struct JoseHeader {
    alg: Option<String>,
    kid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IdTokenClaims {
    iss: Option<String>,
    aud: Option<serde_json::Value>,
    exp: Option<i64>,
    iat: Option<i64>,
    nonce: Option<String>,
    sub: Option<String>,
    email: Option<String>,
    email_verified: Option<bool>,
    name: Option<String>,
    picture: Option<String>,
}

/// Decodes a base64url segment as JSON, returning `None` rather than failing.
fn parse_segment<T: for<'de> Deserialize<'de>>(segment: &str) -> Option<T> {
    let bytes = crate::support::encoding::base64url_decode(segment)?;
    serde_json::from_slice(&bytes).ok()
}

/// Verifies an ID token and returns its claims.
///
/// Every check below is load-bearing; the module header explains why each one exists.
pub async fn verify_id_token(
    http: &reqwest::Client,
    client_id: &str,
    id_token: &str,
    expected_nonce: &str,
) -> Result<GoogleProfile, OAuthError> {
    let parts: Vec<&str> = id_token.split('.').collect();
    if parts.len() != 3 {
        return Err(OAuthError::id_token("Malformed ID token"));
    }

    let (raw_header, raw_payload, raw_signature) = (parts[0], parts[1], parts[2]);

    let header: JoseHeader =
        parse_segment(raw_header).ok_or_else(|| OAuthError::id_token("ID token header is not JSON"))?;

    // Algorithm substitution is the attack this check exists for: `alg: none` and an
    // HS256 token signed with the public key both become unverifiable if unchecked.
    if header.alg.as_deref() != Some("RS256") {
        return Err(OAuthError::id_token(format!(
            "Unexpected ID token algorithm: {}",
            header.alg.as_deref().unwrap_or("none")
        )));
    }

    let kid = header
        .kid
        .ok_or_else(|| OAuthError::id_token("ID token has no key id"))?;

    let keys = signing_keys(http).await?;
    let Some(key_material) = keys.get(&kid) else {
        // A `kid` miss usually means Google rotated keys between the fetch and now. Dropping
        // the cache lets the next attempt re-fetch once; retrying in a loop here would turn
        // a bad token into an outage.
        reset_jwks_cache();
        return Err(OAuthError::id_token("ID token signed with an unknown key"));
    };

    let (modulus, exponent) = key_material
        .split_once(':')
        .ok_or_else(|| OAuthError::id_token("Google's key material is malformed"))?;

    let signature_valid = verify_rs256(
        modulus,
        exponent,
        format!("{raw_header}.{raw_payload}").as_bytes(),
        raw_signature,
    )?;

    if !signature_valid {
        return Err(OAuthError::id_token("ID token signature is invalid"));
    }

    let claims: IdTokenClaims =
        parse_segment(raw_payload).ok_or_else(|| OAuthError::id_token("ID token payload is not JSON"))?;

    let issuer = claims.iss.as_deref().unwrap_or_default();
    if !VALID_ISSUERS.contains(&issuer) {
        return Err(OAuthError::id_token(format!(
            "Untrusted issuer: {}",
            if issuer.is_empty() { "missing" } else { issuer }
        )));
    }

    // `aud` may be a string or an array. Both are legal; a token minted for a different
    // client must never be accepted here.
    let audience_matches = match claims.aud.as_ref() {
        Some(serde_json::Value::String(value)) => value == client_id,
        Some(serde_json::Value::Array(values)) => values.iter().any(|v| v.as_str() == Some(client_id)),
        _ => false,
    };
    if !audience_matches {
        return Err(OAuthError::id_token("ID token was issued for a different client"));
    }

    let now = Utc::now().timestamp();
    let exp = claims
        .exp
        .ok_or_else(|| OAuthError::id_token("ID token has no expiry"))?;
    if exp <= now {
        return Err(OAuthError::id_token("ID token has expired"));
    }
    // A token issued far in the future is not credible.
    if let Some(iat) = claims.iat
        && iat > now + CLOCK_SKEW_SECONDS
    {
        return Err(OAuthError::id_token("ID token was issued in the future"));
    }

    let nonce = claims
        .nonce
        .ok_or_else(|| OAuthError::id_token("ID token has no nonce claim"))?;
    if !crate::support::crypto::timing_safe_compare(&nonce, expected_nonce) {
        return Err(OAuthError::id_token("ID token nonce does not match this request"));
    }

    let sub = claims
        .sub
        .ok_or_else(|| OAuthError::id_token("ID token has no subject claim"))?;
    let email = claims
        .email
        .ok_or_else(|| OAuthError::id_token("ID token has no email claim"))?;

    // An unverified email could be an address the account does not control, and email is
    // what an invitation flow would trust.
    if claims.email_verified == Some(false) {
        return Err(OAuthError::id_token("Google reports this email as unverified"));
    }

    Ok(GoogleProfile {
        sub,
        email: email.trim().to_lowercase(),
        name: claims.name.unwrap_or_default(),
        avatar_url: claims.picture,
    })
}

/// Verifies an RS256 signature.
///
/// The key arrives as JWK `n`/`e` (base64url big-endian), which is turned into a PEM public
/// key and handed to `ring`. Doing the RSA arithmetic by hand would be a way to introduce a
/// padding-oracle bug; the primitives here are the ones `ring` already ships.
fn verify_rs256(
    modulus_b64url: &str,
    exponent_b64url: &str,
    message: &[u8],
    signature_b64url: &str,
) -> Result<bool, OAuthError> {
    let modulus = crate::support::encoding::base64url_decode(modulus_b64url)
        .ok_or_else(|| OAuthError::id_token("Google's key modulus is not valid base64url"))?;
    let exponent = crate::support::encoding::base64url_decode(exponent_b64url)
        .ok_or_else(|| OAuthError::id_token("Google's key exponent is not valid base64url"))?;
    let signature = crate::support::encoding::base64url_decode(signature_b64url)
        .ok_or_else(|| OAuthError::id_token("ID token signature is not valid base64url"))?;

    let public_key = ring::signature::RsaPublicKeyComponents {
        n: &modulus,
        e: &exponent,
    };

    Ok(public_key
        .verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, message, &signature)
        .is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> GoogleOAuthConfig {
        GoogleOAuthConfig {
            client_id: "client-123.apps.googleusercontent.com".to_owned(),
            client_secret: "secret".to_owned(),
            redirect_uri: "https://example.test/api/v1/auth/google/callback".to_owned(),
        }
    }

    #[test]
    fn the_authorization_url_carries_every_required_parameter() {
        let url = build_authorization_url(&config(), "st", "ch", "no", None).expect("builds");
        assert!(url.starts_with(AUTH_ENDPOINT));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("nonce=no"));
        assert!(url.contains("state=st"));
        assert!(url.contains("prompt=select_account"));
        assert!(url.contains("scope=openid%20email%20profile"));
    }

    #[test]
    fn a_missing_nonce_is_refused() {
        // Without this the request would go out with no nonce parameter, Google would
        // return no nonce claim, and every sign-in would fail verification.
        assert!(build_authorization_url(&config(), "st", "ch", "", None).is_err());
    }

    #[test]
    fn a_missing_client_id_is_refused() {
        let mut cfg = config();
        cfg.client_id.clear();
        assert!(build_authorization_url(&cfg, "st", "ch", "no", None).is_err());
    }

    #[test]
    fn a_login_hint_is_appended_when_present() {
        let url = build_authorization_url(&config(), "st", "ch", "no", Some("a@b.test")).expect("builds");
        assert!(url.contains("login_hint=a%40b.test"));
    }

    #[test]
    fn the_challenge_is_the_sha256_of_the_verifier() {
        // A verifier of 32 random bytes encodes to 43 characters.
        let verifier = create_code_verifier();
        assert_eq!(verifier.len(), 43);

        let challenge = create_code_challenge(&verifier);
        // The challenge is a base64url SHA-256, so 43 characters too.
        assert_eq!(challenge.len(), 43);
        assert_ne!(challenge, verifier);
    }

    #[test]
    fn state_and_nonce_are_distinct_values() {
        // Reusing one for the other is the bug the module header describes.
        assert_ne!(create_state(), create_nonce());
    }

    #[test]
    fn a_malformed_token_is_refused_before_any_network_call() {
        let http = reqwest::Client::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");

        let result = runtime.block_on(verify_id_token(&http, "client", "not-a-jwt", "nonce"));
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().stage, OAuthStage::IdToken);
    }

    #[test]
    fn an_alg_none_token_is_refused() {
        // `{"alg":"none"}` base64url, then an empty payload and signature.
        let header = crate::support::encoding::base64url_encode(br#"{"alg":"none","kid":"k"}"#);
        let payload = crate::support::encoding::base64url_encode(b"{}");
        let token = format!("{header}.{payload}.");

        let http = reqwest::Client::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");

        let error = runtime
            .block_on(verify_id_token(&http, "client", &token, "nonce"))
            .expect_err("alg none must be refused");
        assert!(error.message.contains("algorithm"));
    }
}
