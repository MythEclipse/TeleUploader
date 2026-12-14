//! Authentication: cookie sessions, the shared bearer token, and tenant resolution.
//!
//! ## The session is server-side, and that is the point
//!
//! The previous design minted a stateless cookie — `base64url({u,e})` plus an HMAC, with
//! `u` hardcoded to the literal `"admin"` — and rejected any cookie whose `u` was not that
//! string. That is why a second person could not exist, and why logout revoked nothing:
//! there was no server-side record to delete.
//!
//! This version is backed by the `sessions` table. The cookie carries an opaque random
//! token; the database stores only its SHA-256, so:
//!
//! * logout is real — the row is deleted and a replayed cookie stops working;
//! * a session belongs to an actual `users` row, so the tenant is resolved from the caller
//!   rather than from a configured bootstrap id;
//! * sessions expire server-side, not just by an `exp` field the client could be lied to
//!   about.
//!
//! ## The bearer path is kept deliberately
//!
//! `ADMIN_API_TOKEN` still authenticates machine callers (scripts, CI, curl). It has no
//! user row, so it resolves to the configured bootstrap admin — the only path that does.
//! Removing it would break every existing automation, and it is a shared secret an operator
//! controls, not a user credential.
//!
//! ## better-auth is checked first
//!
//! better-auth owns new sign-ins and stores its session token **verbatim** in
//! `auth_session.token`, while `sessions.token_hash` holds only a digest. Aliasing one onto
//! the other would either put a live bearer credential in the digest column or make every
//! lookup an equality match against a value the browser holds. Neither is acceptable, so
//! both are consulted: better-auth first because it is the going concern, then the legacy
//! table, which drains as its cookies expire.

use chrono::{DateTime, Duration, Utc};
use laravel::db;
use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use serde_json::json;

use crate::config::TeleUploaderConfig;
use crate::support::crypto::{hash_session_token, timing_safe_compare};

/// The authenticated caller, with the tenant facts every scoped surface needs.
///
/// Distinct from the transport-level session: this one answers "who, and what may they
/// reach", which requires the database and therefore cannot live on the DTO.
#[derive(Debug, Clone)]
pub struct AuthenticatedCaller {
    pub user_id: Option<String>,
    pub email: Option<String>,
    pub name: Option<String>,
    /// True only for the shared `ADMIN_API_TOKEN` path.
    pub is_shared_admin_token: bool,
    /// `None` for the bearer path, which has no expiry.
    pub expires_at: Option<DateTime<Utc>>,
    pub method: AuthMethod,
}

/// How the caller authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    Cookie,
    Bearer,
    /// No authentication is configured; the deployment is open.
    Disabled,
}

impl AuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cookie => "cookie",
            Self::Bearer => "bearer",
            Self::Disabled => "disabled",
        }
    }
}

/// Raised when a caller is authenticated but may not reach the tenant.
///
/// Carries the status so the HTTP layer does not have to map error strings to status codes
/// — the mistake that previously turned a misconfiguration into a per-request 403
/// indistinguishable from a real denial.
#[derive(Debug, Clone)]
pub struct TenantAccessError {
    pub message: String,
    pub status: StatusCode,
}

impl TenantAccessError {
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: StatusCode::FORBIDDEN,
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl std::fmt::Display for TenantAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TenantAccessError {}

/// Builds the `Set-Cookie` attributes.
///
/// `Secure` is set only when the deployment is https. It used to be unconditional, which is
/// why login over plain http silently produced a 200 and a browser that dropped the cookie.
fn cookie_attributes(base_url: &str, max_age_seconds: i64) -> String {
    let mut attributes = vec![
        format!("Max-Age={max_age_seconds}"),
        "Path=/".to_owned(),
        "HttpOnly".to_owned(),
        "SameSite=Lax".to_owned(),
    ];
    if base_url.starts_with("https://") {
        attributes.push("Secure".to_owned());
    }
    attributes.join("; ")
}

/// Creates the `Set-Cookie` value for a real session token.
pub fn create_session_cookie(config: &TeleUploaderConfig, token: &str) -> String {
    let max_age_seconds = (config.session_max_age_ms / 1000).max(1) as i64;
    format!(
        "{}={token}; {}",
        config.session_cookie_name,
        cookie_attributes(&config.base_url, max_age_seconds)
    )
}

/// Creates a `Set-Cookie` value that expires the session cookie.
pub fn clear_session_cookie(config: &TeleUploaderConfig) -> String {
    format!(
        "{}=; {}",
        config.session_cookie_name,
        cookie_attributes(&config.base_url, 0)
    )
}

/// Finds a named cookie's value in a raw `Cookie` header.
pub fn find_cookie_value<'a>(cookie_header: &'a str, cookie_name: &str) -> Option<&'a str> {
    for raw_cookie in cookie_header.split(';') {
        let cookie = raw_cookie.trim();
        let Some(equals) = cookie.find('=') else {
            continue;
        };
        if equals == 0 {
            continue;
        }
        if &cookie[..equals] == cookie_name {
            return Some(&cookie[equals + 1..]);
        }
    }
    None
}

/// Extracts the opaque session token from a request.
pub fn read_session_token<'a>(request: &'a Request, cookie_name: &str) -> Option<&'a str> {
    request
        .header("cookie")
        .and_then(|header| find_cookie_value(header, cookie_name))
}

/// Validates a `Bearer` token against the shared admin token.
pub fn check_bearer_token(auth_header: Option<&str>, secret: &str) -> bool {
    if secret.is_empty() {
        return false;
    }
    let Some(header) = auth_header else {
        return false;
    };
    let Some(token) = header.strip_prefix("Bearer ") else {
        return false;
    };
    let token = token.trim();
    !token.is_empty() && timing_safe_compare(token, secret)
}

/// Reads the caller from better-auth's own session table.
///
/// better-auth stores the session token verbatim in `auth_session.token`, so this is an
/// equality match against the cookie value rather than a digest. That difference is why
/// this is a separate query and not a shared helper with the legacy path.
async fn resolve_better_auth_session(config: &TeleUploaderConfig, request: &Request) -> Option<AuthenticatedCaller> {
    // better-auth's cookie names: `better-auth.session_token`, or the `__Secure-` prefix
    // when it runs on https.
    let candidates = ["better-auth.session_token", "__Secure-better-auth.session_token"];

    let cookie_header = request.header("cookie")?;
    let token = candidates
        .iter()
        .find_map(|name| find_cookie_value(cookie_header, name))?;

    // better-auth signs the cookie as `<token>.<signature>`; only the token is stored.
    let raw_token = token.rsplit_once('.').map(|(head, _)| head).unwrap_or(token);

    let row = db::query!(
        "SELECT au.id AS auth_id, au.email, au.name, u.id AS bridged_id
         FROM auth_session s
         JOIN auth_user au ON au.id = s.user_id
         LEFT JOIN users u ON u.email = au.email
         WHERE s.token = {raw_token}
           AND s.expires_at > (now() AT TIME ZONE 'UTC')
         LIMIT 1"
    )
    .select_one()
    .await
    .ok()??;

    // better-auth's `auth_user.id` is TEXT while every consumer of `caller.user_id` treats
    // it as a `users.id` UUID: it becomes a membership lookup and an `uploader_user_id`.
    // Resolving the bridged row keeps the two id spaces from being conflated. It is a
    // `LEFT JOIN` in the query above rather than a second round trip: this runs on every
    // page render, and a bridged account is the common case, not an edge one.
    let better_auth_user_id: String = row.try_get("auth_id").ok()?;
    let email: String = row.try_get("email").ok()?;
    let name: String = row.try_get("name").ok().unwrap_or_default();
    let bridged: Option<uuid::Uuid> = row.try_get("bridged_id").ok();

    let _ = config;

    Some(AuthenticatedCaller {
        user_id: Some(match bridged {
            Some(id) => id.to_string(),
            None => better_auth_user_id,
        }),
        email: Some(email),
        name: Some(name),
        is_shared_admin_token: false,
        expires_at: None,
        method: AuthMethod::Cookie,
    })
}

/// Resolves the authenticated caller for a request.
///
/// Order: better-auth, then the legacy session table, then the bearer token. Returns `None`
/// when the request carries no usable credential.
pub async fn get_authenticated_caller(config: &TeleUploaderConfig, request: &Request) -> Option<AuthenticatedCaller> {
    if let Some(caller) = resolve_better_auth_session(config, request).await {
        return Some(caller);
    }

    if let Some(token) = read_session_token(request, &config.session_cookie_name) {
        let token_hash = hash_session_token(token);

        // `now() AT TIME ZONE 'UTC'` normalises the naive `expires_at` column against the
        // `timestamptz` now(). Comparing them directly makes the answer depend on the
        // server's TimeZone: on a +07 host a session written to expire in two minutes read
        // back as already expired, because the naive value was interpreted as +07 while it
        // had been stored as UTC.
        let resolved = db::query!(
            "SELECT s.id AS session_id, s.user_id, s.expires_at, u.id, u.email, u.name
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = {token_hash}
               AND s.expires_at > (now() AT TIME ZONE 'UTC')
             LIMIT 1"
        )
        .select_one()
        .await
        .ok()
        .flatten();

        if let Some(row) = resolved {
            let user_id: uuid::Uuid = row.try_get("id").ok()?;
            let email: String = row.try_get("email").ok()?;
            let name: String = row.try_get("name").ok().unwrap_or_default();

            return Some(AuthenticatedCaller {
                user_id: Some(user_id.to_string()),
                email: Some(email),
                name: Some(name),
                is_shared_admin_token: false,
                expires_at: None,
                method: AuthMethod::Cookie,
            });
        }
        // A present-but-invalid cookie falls through to the bearer check rather than
        // short-circuiting: a machine caller may legitimately send both.
    }

    if check_bearer_token(request.header("authorization"), &config.admin_api_token) {
        return Some(AuthenticatedCaller {
            user_id: None,
            email: None,
            name: None,
            is_shared_admin_token: true,
            expires_at: None,
            method: AuthMethod::Bearer,
        });
    }

    None
}

/// The organization a caller may operate on, and their role in it.
#[derive(Debug, Clone)]
pub struct TenantScope {
    pub organization_id: uuid::Uuid,
    /// The display name, selected with the membership. A page heading needs it, and asking
    /// for it in a second query was one round trip per page render.
    pub name: String,
    pub role: String,
}

impl TenantScope {
    /// Whether the caller may write to this tenant.
    pub fn can_write(&self) -> bool {
        matches!(self.role.as_str(), "owner" | "admin" | "member")
    }

    /// Whether the caller may manage the organization and its credentials.
    pub fn can_manage(&self) -> bool {
        matches!(self.role.as_str(), "owner" | "admin")
    }
}

/// Resolves the bootstrap organization.
///
/// Used by the shared-token path, which has no user row and therefore no membership. The
/// row is found by slug; the migration that introduced organizations created it.
async fn bootstrap_organization() -> Result<(uuid::Uuid, String), TenantAccessError> {
    let row = db::query!("SELECT id, name FROM organizations WHERE slug = 'default' LIMIT 1")
        .select_one()
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            TenantAccessError::unavailable(
                "The bootstrap organization is missing. Run the migrations, or sign in to provision one.",
            )
        })?;

    let id: uuid::Uuid = row
        .try_get("id")
        .map_err(|_| TenantAccessError::unavailable("The bootstrap organization has no id."))?;
    let name: String = row
        .try_get("name")
        .map_err(|_| TenantAccessError::unavailable("The bootstrap organization has no name."))?;

    Ok((id, name))
}

/// Resolves which organization a caller may operate on — the tenant boundary.
///
/// The rule:
///
/// * a session caller resolves to an organization they are actually a member of;
/// * the requested slug is optional — absent, the caller's personal organization is used;
/// * a slug the caller is not a member of is a 403, never a silent fallback to their own
///   organization, which would make a shared link show the wrong files;
/// * the bearer caller (no user row) resolves to the configured bootstrap organization,
///   which is the pre-existing single-tenant behaviour.
pub async fn resolve_caller_organization(
    caller: &AuthenticatedCaller,
    requested_slug: Option<&str>,
) -> Result<TenantScope, TenantAccessError> {
    let Some(user_id) = caller.user_id.as_deref() else {
        // Shared admin token: single-tenant behaviour. This is the only path that does not
        // consult `members`.
        let (organization_id, name) = bootstrap_organization().await?;
        return Ok(TenantScope {
            organization_id,
            name,
            role: "owner".to_owned(),
        });
    };

    let user_id = user_id
        .parse::<uuid::Uuid>()
        .map_err(|_| TenantAccessError::forbidden("This session does not identify a valid user. Sign in again."))?;

    if let Some(slug) = requested_slug.filter(|s| !s.is_empty()) {
        // The JOIN on members is the authorization: an organization the caller is not a
        // member of is indistinguishable from a nonexistent one, which stops the endpoint
        // from confirming that another tenant's organization exists.
        let row = db::query!(
            "SELECT o.id, o.name, m.role
             FROM organizations o
             JOIN members m ON m.organization_id = o.id
             WHERE o.slug = {slug} AND m.user_id = {user_id}
             LIMIT 1"
        )
        .select_one()
        .await
        .map_err(|_| TenantAccessError::unavailable("The organization lookup failed."))?;

        let Some(row) = row else {
            return Err(TenantAccessError::forbidden(format!(
                "You are not a member of the organization \"{slug}\"."
            )));
        };

        let organization_id: uuid::Uuid = row
            .try_get("id")
            .map_err(|_| TenantAccessError::unavailable("The organization lookup returned no id."))?;
        let name: String = row
            .try_get("name")
            .map_err(|_| TenantAccessError::unavailable("The organization lookup returned no name."))?;
        let role: String = row.try_get("role").unwrap_or_else(|_| "member".to_owned());

        return Ok(TenantScope {
            organization_id,
            name,
            role,
        });
    }

    // No slug: the caller's personal workspace, which every user has after sign-in. This
    // keeps `/api/v1/buckets` working without the client having to know a slug first.
    let rows = db::query!(
        "SELECT o.id, o.name, m.role
         FROM members m
         JOIN organizations o ON o.id = m.organization_id
         WHERE m.user_id = {user_id}
         ORDER BY (m.role = 'owner') DESC, o.name ASC
         LIMIT 1"
    )
    .select()
    .await
    .map_err(|_| TenantAccessError::unavailable("The organization lookup failed."))?;

    let Some(row) = rows.into_iter().next() else {
        return Err(TenantAccessError::forbidden(
            "No organization is available for this account. Sign out and sign in again to provision one.",
        ));
    };

    let organization_id: uuid::Uuid = row
        .try_get("id")
        .map_err(|_| TenantAccessError::unavailable("The organization lookup returned no id."))?;
    let name: String = row
        .try_get("name")
        .map_err(|_| TenantAccessError::unavailable("The organization lookup returned no name."))?;
    let role: String = row.try_get("role").unwrap_or_else(|_| "member".to_owned());

    Ok(TenantScope {
        organization_id,
        name,
        role,
    })
}

/// Rejects an unauthenticated request to a protected route.
///
/// Auth-disabled deployments pass through: the documented open mode is one where the bucket
/// surface accepts writes, and refusing here would make the client and the server disagree
/// about the deployment's own capability.
#[middleware]
pub async fn require_auth(config: Inject<TeleUploaderConfig>, request: Request, next: Next) -> Response {
    if !config.is_auth_enabled() {
        return next.run(request).await;
    }

    match get_authenticated_caller(&config, &request).await {
        Some(caller) => {
            let mut request = request;
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        None => Response::new((
            StatusCode::UNAUTHORIZED,
            laravel::http::Json(json!({
                "error": "Unauthorized",
                "googleEnabled": config.is_google_auth_configured(),
            })),
        )),
    }
}

/// The number of milliseconds a session lasts.
pub fn session_lifetime(config: &TeleUploaderConfig) -> Duration {
    Duration::milliseconds(config.session_max_age_ms as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_parsing_skips_valueless_segments() {
        let header = "a=1; ; tu_session=abc123; b=2";
        assert_eq!(find_cookie_value(header, "tu_session"), Some("abc123"));
        assert_eq!(find_cookie_value(header, "missing"), None);
    }

    #[test]
    fn cookie_parsing_keeps_equals_inside_the_value() {
        let header = "tu_session=a=b=c";
        assert_eq!(find_cookie_value(header, "tu_session"), Some("a=b=c"));
    }

    #[test]
    fn bearer_requires_the_prefix_and_a_non_empty_token() {
        assert!(check_bearer_token(Some("Bearer secret"), "secret"));
        assert!(!check_bearer_token(Some("Bearer wrong"), "secret"));
        assert!(!check_bearer_token(Some("secret"), "secret"));
        assert!(!check_bearer_token(Some("Bearer "), "secret"));
        // An empty configured secret must never authenticate anything.
        assert!(!check_bearer_token(Some("Bearer "), ""));
        assert!(!check_bearer_token(Some("Bearer anything"), ""));
    }

    #[test]
    fn cookie_attributes_add_secure_only_for_https() {
        assert!(cookie_attributes("https://x.test", 60).contains("Secure"));
        assert!(!cookie_attributes("http://x.test", 60).contains("Secure"));
    }
}
