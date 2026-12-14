//! Authentication routes: Google sign-in, session probe, logout.
//!
//! ## The flow, end to end
//!
//! 1. `GET /api/v1/auth/google?redirect=/some/path`
//!    mints `state`, a PKCE verifier **and** a `nonce`, persists all three in `oauth_states`,
//!    and 302s to Google. Nothing in the query string is trusted except a same-origin path.
//! 2. `GET /api/v1/auth/google/callback?code=…&state=…`
//!    consumes `state` with a single-use `DELETE` — that delete *is* the replay check —
//!    exchanges the code, verifies the ID token including its `nonce`, upserts the user,
//!    provisions their personal organization, mints a session, sets the cookie, and 302s on.
//! 3. `GET /api/v1/auth/session`
//!    resolves the cookie and returns the profile plus the organizations the caller may
//!    switch to.
//! 4. `POST /api/v1/auth/logout`
//!    deletes the session row, then clears the cookie.
//!
//! ## Why the callback is here and not in the SPA
//!
//! The session cookie is `HttpOnly` and `Path=/`, so it must be set by the origin serving the
//! API. The callback 302s the browser into the SPA afterwards, which is exactly why
//! `?redirect=` is validated to a same-origin **path** rather than accepted as an absolute
//! URL — that value goes straight into a `Location` header, the one place an unvalidated
//! value becomes an open redirect.

use chrono::Duration;
use laravel::http::{Json, Request, Response, StatusCode};
use laravel::model::create;
use laravel::prelude::Inject;
use serde_json::json;

use crate::config::TeleUploaderConfig;
use crate::http::middleware::auth::{
    AuthMethod, clear_session_cookie, create_session_cookie, get_authenticated_caller, read_session_token,
};
use crate::models::member::{Member, ROLE_OWNER};
use crate::models::oauth_state::OAuthState;
use crate::models::organization::Organization;
use crate::models::session::Session;
use crate::models::user::User;
use crate::services::oauth::{self, GoogleOAuthConfig};

/// How long a pending authorization stays valid: ten minutes.
const OAUTH_STATE_TTL: Duration = Duration::minutes(10);

/// Validates a post-login redirect target.
///
/// Accepts only a same-origin absolute path. A value carrying a scheme (`https://…`) or a
/// protocol-relative `//host` is discarded, because it is written straight into `Location`.
pub fn safe_redirect_path(raw: Option<&str>) -> String {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return "/".to_owned();
    };
    // `//evil.test` is protocol-relative and leaves the origin.
    if !raw.starts_with('/') || raw.starts_with("//") {
        return "/".to_owned();
    }
    // Some browsers normalise `\` to `/`, so `/\evil.test` also leaves the origin. Rejecting
    // the character outright beats reasoning about each normalisation.
    if raw.contains('\\') || raw.contains("://") {
        return "/".to_owned();
    }
    raw.to_owned()
}

/// The Google client configuration, or `None` when unconfigured.
fn google_config(config: &TeleUploaderConfig) -> Option<GoogleOAuthConfig> {
    if !config.is_google_auth_configured() {
        return None;
    }
    Some(GoogleOAuthConfig {
        client_id: config.google_client_id.clone(),
        client_secret: config.google_client_secret.clone(),
        redirect_uri: config.google_redirect_uri.clone(),
    })
}

/// A query parameter from the request.
fn query_param(request: &Request, name: &str) -> Option<String> {
    crate::http::s3::query_pairs(request)
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
}

/// `GET /api/v1/auth/google` — starts the flow.
pub async fn google_start(config: Inject<TeleUploaderConfig>, request: Request) -> Response {
    let Some(google) = google_config(&config) else {
        return Response::new((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "error": "Google sign-in is not configured on this server \
                          (GOOGLE_CLIENT_ID/GOOGLE_CLIENT_SECRET)."
            })),
        ));
    };

    let redirect_to = safe_redirect_path(query_param(&request, "redirect").as_deref());

    let state = oauth::create_state();
    let nonce = oauth::create_nonce();
    let code_verifier = oauth::create_code_verifier();
    let code_challenge = oauth::create_code_challenge(&code_verifier);

    let expires_at = chrono::Utc::now() + OAUTH_STATE_TTL;
    let expires_at: laravel::time::Timestamp = expires_at
        .to_rfc3339()
        .parse()
        .unwrap_or_else(|_| unreachable!("a formatted timestamp always parses"));

    if let Err(error) = create!(OAuthState {
        state: &state,
        nonce: &nonce,
        code_verifier: &code_verifier,
        redirect_to: &redirect_to,
        expires_at: expires_at,
    })
    .await
    {
        tracing::error!(error = %error, "could not persist the OAuth state");
        return Response::new((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Could not start the sign-in flow." })),
        ));
    }

    let authorization_url = match oauth::build_authorization_url(&google, &state, &code_challenge, &nonce, None) {
        Ok(url) => url,
        Err(error) => {
            return Response::new((StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": error.message }))));
        }
    };

    let mut response = Response::new((StatusCode::FOUND, ""));
    response = response
        .with_header("location", authorization_url)
        // The authorize URL carries `state` and `nonce`, both one-time credentials for this
        // flow. A shared cache must never store it.
        .with_header("cache-control", "no-store");
    response
}

/// `GET /api/v1/auth/google/callback` — completes the flow.
pub async fn google_callback(config: Inject<TeleUploaderConfig>, request: Request) -> Response {
    let Some(google) = google_config(&config) else {
        return Response::new((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "Google sign-in is not configured on this server." })),
        ));
    };

    // A user who cancels on Google's consent screen lands here. That is a normal outcome, so
    // it is a 400 the SPA renders, not a logged server failure.
    if let Some(declined) = query_param(&request, "error") {
        return Response::new((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("Sign-in was cancelled ({declined}).") })),
        ));
    }

    let (Some(code), Some(state)) = (query_param(&request, "code"), query_param(&request, "state")) else {
        return Response::new((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Missing code or state parameter." })),
        ));
    };

    // Single-use: this DELETE is the replay check. A second callback carrying the same state
    // finds nothing, which also covers a replayed URL with no extra bookkeeping.
    let pending = match OAuthState::query().filter(OAuthState::state.eq(&state)).first().await {
        Ok(pending) => pending,
        Err(error) => {
            tracing::error!(error = %error, "could not read the OAuth state");
            return Response::new((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "Could not complete sign-in." })),
            ));
        }
    };

    // Consuming the row is the replay check, so the delete happens before the exchange: a
    // second callback carrying the same state finds nothing even if the first one is still
    // in flight.
    if pending.is_some()
        && let Err(error) = OAuthState::query().filter(OAuthState::state.eq(&state)).delete().await
    {
        tracing::error!(error = %error, "could not consume the OAuth state");
        return Response::new((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Could not complete sign-in." })),
        ));
    }

    let Some(pending) = pending else {
        return Response::new((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "This sign-in link has expired or was already used. Try again." })),
        ));
    };

    // An expired row is as good as absent.
    if crate::support::time::to_utc(pending.expires_at) < chrono::Utc::now() {
        return Response::new((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "This sign-in link has expired. Try again." })),
        ));
    }

    let http = reqwest::Client::new();

    // The nonce stored at the start of THIS flow, not the `state` value: `state` was never
    // sent to Google as the nonce parameter, so Google never put it in the token and
    // comparing the claim against it rejected every correct sign-in.
    let profile =
        match oauth::exchange_code_for_profile(&http, &google, &code, &pending.code_verifier, &pending.nonce).await {
            Ok(profile) => profile,
            Err(error) => {
                tracing::error!(stage = ?error.stage, error = %error.message, "Google sign-in failed");

                // A configuration fault is the operator's problem, not the visitor's: a 503
                // naming it beats a generic 400 that sends people to support with nothing
                // actionable.
                let status = if error.stage == oauth::OAuthStage::Config {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::BAD_REQUEST
                };

                return Response::new((status, Json(json!({ "error": error.message }))));
            }
        };

    match sign_in(&config, &profile, request.header("user-agent")).await {
        Ok((token, user_id)) => {
            tracing::info!(%user_id, email = %profile.email, "user signed in");

            let mut response = Response::new((StatusCode::FOUND, ""));
            response = response
                .with_header("location", safe_redirect_path(Some(&pending.redirect_to)))
                .with_header("set-cookie", create_session_cookie(&config, &token))
                .with_header("cache-control", "no-store");
            response
        }
        Err(message) => {
            tracing::error!(error = %message, "could not complete sign-in");
            Response::new((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": message }))))
        }
    }
}

/// Upserts the user, provisions their organization, and mints a session.
async fn sign_in(
    config: &TeleUploaderConfig,
    profile: &oauth::GoogleProfile,
    user_agent: Option<&str>,
) -> Result<(String, String), String> {
    // The join key is `google_sub`, not the email: an account's email can change and a
    // Workspace admin can reassign one, while `sub` is immutable. An email-keyed upsert can
    // therefore hand one person's files to another.
    let existing = User::query()
        .filter(User::google_sub.eq(&profile.sub))
        .first()
        .await
        .map_err(|e| e.to_string())?;

    let user = match existing {
        Some(existing) => {
            laravel::model::update!(User::query().filter(User::id.eq(existing.id)) {
                email: &profile.email,
                name: &profile.name,
                avatar_url: profile.avatar_url.as_deref(),
            })
            .await
            .map_err(|e| e.to_string())?;
            existing
        }
        None => {
            // A first sign-in may arrive with an email already present from a different
            // provider. Matching it here is safe because `sub` was absent, and refusing
            // would strand a user who is in fact the same person.
            let by_email = User::query()
                .filter(User::email.eq(&profile.email))
                .first()
                .await
                .map_err(|e| e.to_string())?;

            match by_email {
                Some(existing) => {
                    laravel::model::update!(User::query().filter(User::id.eq(existing.id)) {
                        google_sub: Some(&profile.sub),
                        name: &profile.name,
                        avatar_url: profile.avatar_url.as_deref(),
                    })
                    .await
                    .map_err(|e| e.to_string())?;
                    existing
                }
                None => create!(User {
                    email: &profile.email,
                    name: &profile.name,
                    avatar_url: profile.avatar_url.as_deref(),
                    google_sub: Some(&profile.sub),
                })
                .await
                .map_err(|e| e.to_string())?,
            }
        }
    };

    ensure_personal_organization(&user).await?;

    let token = crate::support::crypto::random_token(32);
    let token_hash = crate::support::crypto::hash_session_token(&token);

    let expires_at = chrono::Utc::now() + chrono::Duration::milliseconds(config.session_max_age_ms as i64);
    let expires_at: laravel::time::Timestamp = expires_at
        .to_rfc3339()
        .parse()
        .unwrap_or_else(|_| unreachable!("a formatted timestamp always parses"));

    create!(Session {
        user_id: user.id,
        token_hash: &token_hash,
        expires_at: expires_at,
        user_agent: user_agent.map(|agent| agent.chars().take(500).collect::<String>()),
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok((token, user.id.to_string()))
}

/// Ensures the user owns a personal organization.
///
/// The partial unique index on `personal_owner_user_id` is what stops a double-click from
/// creating two, so a concurrent sign-in races into a unique violation rather than a
/// duplicate tenant. That violation is treated as success: the organization exists.
async fn ensure_personal_organization(user: &User) -> Result<(), String> {
    let existing = Organization::query()
        .filter(Organization::personal_owner_user_id.eq(user.id))
        .first()
        .await
        .map_err(|e| e.to_string())?;

    if existing.is_some() {
        return Ok(());
    }

    let fragment = crate::support::slug::slug_fragment(&user.email);

    // The slug must be unique across organizations; a collision retries with a suffix.
    let mut slug = fragment.clone();
    let mut attempt = 1u32;
    while Organization::query()
        .filter(Organization::slug.eq(&slug))
        .first()
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        slug = crate::support::slug::slug_with_suffix(&fragment, attempt);
        attempt += 1;
        if attempt > 50 {
            return Err("Could not derive a unique organization slug.".to_owned());
        }
    }

    let name = if user.name.trim().is_empty() {
        format!("{}'s workspace", user.email.split('@').next().unwrap_or("Personal"))
    } else {
        format!("{}'s workspace", user.name)
    };

    let organization = create!(Organization {
        name: &name,
        slug: &slug,
        personal_owner_user_id: Some(user.id),
    })
    .await;

    let organization = match organization {
        Ok(organization) => organization,
        Err(error) => {
            // A concurrent sign-in may have created it; that is success, not a failure.
            if let Some(existing) = Organization::query()
                .filter(Organization::personal_owner_user_id.eq(user.id))
                .first()
                .await
                .map_err(|e| e.to_string())?
            {
                existing
            } else {
                return Err(error.to_string());
            }
        }
    };

    // The membership is what every tenant lookup joins on. Without it the user would own an
    // organization they cannot reach.
    let already_member = Member::query()
        .filter(Member::organization_id.eq(organization.id))
        .filter(Member::user_id.eq(user.id.to_string()))
        .first()
        .await
        .map_err(|e| e.to_string())?;

    if already_member.is_none() {
        create!(Member {
            organization_id: organization.id,
            user_id: user.id.to_string(),
            role: ROLE_OWNER,
        })
        .await
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// `GET /api/v1/auth/session` — who is asking.
///
/// Answers 200 when authenticated and 401 when not, but **not** 404 for the auth-disabled
/// case: `googleEnabled` in the body is a clearer signal than a status code the SPA has to
/// interpret, and a 404 makes a healthy endpoint look missing.
///
/// The auth-disabled case is a 200 rather than a 401 on purpose. `require_auth` is a
/// pass-through there and the bucket surface accepts writes, so a 401 would tell the
/// dashboard it is read-only while the API would happily perform the write — the client and
/// the server disagreeing about the deployment's own capability.
pub async fn session(config: Inject<TeleUploaderConfig>, request: Request) -> Response {
    let caller = get_authenticated_caller(&config, &request).await;

    let Some(caller) = caller else {
        if config.is_auth_enabled() {
            // The 401 still carries `googleEnabled`, and it has to: an anonymous visitor is
            // exactly the caller who needs to know whether a Sign-in button will work.
            return Response::new((
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "Unauthorized",
                    "googleEnabled": config.is_google_auth_configured(),
                })),
            ));
        }

        // The documented open deployment.
        let organizations = crate::services::usage::bootstrap_organization_summary()
            .await
            .map(|summary| vec![summary])
            .unwrap_or_default();

        return Response::new((
            StatusCode::OK,
            Json(json!({
                "userId": config.bootstrap_admin_id,
                "email": "",
                "name": "Open deployment (no authentication)",
                "avatarUrl": null,
                "expiresAt": null,
                "method": AuthMethod::Disabled.as_str(),
                "organizations": organizations,
                "googleEnabled": config.is_google_auth_configured(),
            })),
        ));
    };

    let organizations = match caller.user_id.as_deref().and_then(|id| id.parse::<uuid::Uuid>().ok()) {
        Some(user_id) => crate::services::usage::organizations_for_user(user_id)
            .await
            .unwrap_or_default(),
        None => crate::services::usage::bootstrap_organization_summary()
            .await
            .map(|summary| vec![summary])
            .unwrap_or_default(),
    };

    Response::new((
        StatusCode::OK,
        Json(json!({
            "userId": caller.user_id.clone().unwrap_or_else(|| config.bootstrap_admin_id.clone()),
            "email": caller.email.clone().unwrap_or_else(|| "admin (shared token)".to_owned()),
            "name": caller.name.clone().unwrap_or_else(|| "Shared admin token".to_owned()),
            "avatarUrl": null,
            "expiresAt": caller.expires_at.map(|t| t.to_rfc3339()),
            "method": caller.method.as_str(),
            "organizations": organizations,
            "googleEnabled": config.is_google_auth_configured(),
        })),
    ))
}

/// `POST /api/v1/auth/logout` — revokes the session server-side, then clears the cookie.
///
/// This is the behaviour the previous stateless design could not offer: there was no
/// server-side record, so logout only asked the browser to forget its copy.
pub async fn logout(config: Inject<TeleUploaderConfig>, request: Request) -> Response {
    if let Some(token) = read_session_token(&request, &config.session_cookie_name) {
        let token_hash = crate::support::crypto::hash_session_token(token);

        // Best-effort. The cookie is cleared regardless, and the row is swept when it
        // expires — a database blip must not leave the browser holding a cookie it believes
        // is still good.
        if let Err(error) = Session::query()
            .filter(Session::token_hash.eq(&token_hash))
            .delete()
            .await
        {
            tracing::error!(error = %error, "could not revoke the session on logout");
        }
    }

    let mut response = Response::new((StatusCode::OK, Json(json!({ "success": true }))));
    response = response.with_header("set-cookie", clear_session_cookie(&config));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absolute_url_is_refused() {
        assert_eq!(safe_redirect_path(Some("https://evil.test")), "/");
        assert_eq!(safe_redirect_path(Some("http://evil.test/x")), "/");
    }

    #[test]
    fn a_protocol_relative_url_is_refused() {
        assert_eq!(safe_redirect_path(Some("//evil.test")), "/");
    }

    #[test]
    fn a_backslash_is_refused() {
        // Some browsers normalise `\` to `/`, so `/\evil.test` leaves the origin.
        assert_eq!(safe_redirect_path(Some("/\\evil.test")), "/");
    }

    #[test]
    fn a_same_origin_path_is_kept() {
        assert_eq!(safe_redirect_path(Some("/buckets/assets")), "/buckets/assets");
        assert_eq!(safe_redirect_path(Some("/")), "/");
    }

    #[test]
    fn an_absent_redirect_is_the_root() {
        assert_eq!(safe_redirect_path(None), "/");
        assert_eq!(safe_redirect_path(Some("")), "/");
    }
}
