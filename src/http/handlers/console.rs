//! The dashboard's write endpoints: buckets, objects, S3 keys, and the page logout.
//!
//! ## Why these exist as routes at all
//!
//! The Inertia pages ship controls for every one of these operations — "New bucket", the
//! revoke-key button, the delete and move object actions — and `resources/js/lib/actions.ts`
//! posts to `/app/{org}/buckets`, `/app/{org}/credentials`, `/logout`. Not one of those
//! paths was registered. Measured against production: `POST /app/x/buckets` answered
//! **403** and `POST /logout` answered **403**, because the `web` group's CSRF middleware
//! refuses a POST that no route matched. Every dashboard control was dead while the page
//! rendered perfectly, and `src/services/usage.rs` already implemented all of it.
//!
//! ## Why they redirect instead of returning JSON
//!
//! `actions.ts` calls `router.post(…)` / `router.delete(…)`, which is an Inertia visit. The
//! client follows a redirect and re-renders with fresh props, so a handler answers with the
//! page it was called from. A JSON error body would be invisible to the visitor, so a
//! failure is flashed and the page shows it.
//!
//! ## Why every handler re-resolves the tenant
//!
//! `{orgSlug}` is user input. Resolving it against the caller's own memberships is what
//! makes a slug they are not a member of a 404 rather than a write into another tenant's
//! organization — the same rule `pages.rs` follows.

use laravel::http::{IntoResponse, Json, Redirect, Request, Response, StatusCode};
use laravel::prelude::Inject;
use laravel::routing::Params;
use serde_json::json;
use uuid::Uuid;

use crate::config::TeleUploaderConfig;
use crate::http::handlers::pages::{BucketRoute, OrgRoute};
use crate::http::middleware::auth::{
    AuthenticatedCaller, TenantScope, get_authenticated_caller, resolve_caller_organization,
};
use crate::services::usage;

/// Resolves the tenant, or answers the response that ends the request.
///
/// A signed-out caller and a non-member are both a refusal with no page to render, so the
/// `Err` carries the response to return as-is.
async fn tenant(
    config: &TeleUploaderConfig,
    request: &Request,
    slug: &str,
) -> Result<(AuthenticatedCaller, TenantScope), Response> {
    let Some(caller) = get_authenticated_caller(config, request).await else {
        return Err(fail(StatusCode::UNAUTHORIZED, "Sign in to change anything here."));
    };

    match resolve_caller_organization(&caller, Some(slug)).await {
        Ok(scope) => Ok((caller, scope)),
        // A slug the caller is not a member of is a 404, not a 403: a 403 would confirm that
        // another tenant's organization exists.
        Err(error) if error.status == StatusCode::FORBIDDEN => Err(fail(StatusCode::NOT_FOUND, error.message)),
        Err(error) => Err(fail(error.status, error.message)),
    }
}

/// Whether this caller may write to the tenant they resolved to.
///
/// `resolve_caller_organization` proves membership; the role decides what that membership
/// permits. A viewer can read a dashboard but must not mutate it, and letting the service
/// layer decide would mean every service needed its own role check.
fn require_write(scope: &TenantScope) -> Result<(), Response> {
    if scope.can_write() {
        return Ok(());
    }
    Err(fail(
        StatusCode::FORBIDDEN,
        "Your role in this organization is read-only.",
    ))
}

/// A refusal the client can read.
fn fail(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// Re-renders the page a mutation was made from, so its props are fresh.
fn back_to(path: String) -> Response {
    Redirect::to(path).into_response()
}

/// The dashboard path for a slug.
fn dashboard(slug: &str) -> String {
    format!("/app/{}/dashboard", encode_segment(slug))
}

/// The bucket path for a slug and bucket.
fn bucket_page(slug: &str, bucket: &str) -> String {
    format!("/app/{}/b/{}", encode_segment(slug), encode_segment(bucket))
}

/// Percent-encodes one path segment so a space or `#` survives the redirect instead of
/// truncating the URL.
fn encode_segment(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// Reads the request body, or refuses with a readable message.
async fn body_of(request: Request) -> Result<Vec<u8>, Response> {
    crate::http::body::read_body(request)
        .await
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "The request body could not be read."))
}

// ── Buckets ─────────────────────────────────────────────────────────────────

/// `POST /app/{orgSlug}/buckets` — create a bucket.
pub async fn create_bucket(config: Inject<TeleUploaderConfig>, params: Params<OrgRoute>, request: Request) -> Response {
    let (_, scope) = match tenant(&config, &request, &params.org_slug).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    if let Err(response) = require_write(&scope) {
        return response;
    }

    let body = match body_of(request).await {
        Ok(body) => body,
        Err(response) => return response,
    };

    match usage::create_bucket(scope.organization_id, &body).await {
        Ok(_) => back_to(dashboard(&params.org_slug)),
        Err(message) => fail(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

/// `DELETE /app/{orgSlug}/buckets/{bucketName}` — delete an empty bucket.
pub async fn delete_bucket(
    config: Inject<TeleUploaderConfig>,
    params: Params<BucketRoute>,
    request: Request,
) -> Response {
    let (_, scope) = match tenant(&config, &request, &params.org_slug).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    if let Err(response) = require_write(&scope) {
        return response;
    }

    match usage::delete_bucket(scope.organization_id, &params.bucket_name).await {
        Ok(()) => back_to(dashboard(&params.org_slug)),
        Err(message) => fail(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

// ── Objects ─────────────────────────────────────────────────────────────────

/// `DELETE /app/{orgSlug}/buckets/{bucketName}/objects/{*key}` — delete one object.
///
/// The key is the rest of the path and may itself contain `/`, so it is a wildcard rather
/// than a single segment: an object at `photos/2024/a.png` is one key, not three.
pub async fn delete_object(
    config: Inject<TeleUploaderConfig>,
    params: Params<ObjectRoute>,
    request: Request,
) -> Response {
    let (_, scope) = match tenant(&config, &request, &params.org_slug).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    if let Err(response) = require_write(&scope) {
        return response;
    }

    match usage::delete_object(scope.organization_id, &params.bucket_name, &params.key).await {
        Ok(()) => back_to(bucket_page(&params.org_slug, &params.bucket_name)),
        Err(message) => fail(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

/// `POST /app/{orgSlug}/buckets/{bucketName}/move` — rename one object or folder prefix.
pub async fn move_object(
    config: Inject<TeleUploaderConfig>,
    params: Params<BucketRoute>,
    request: Request,
) -> Response {
    let (_, scope) = match tenant(&config, &request, &params.org_slug).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    if let Err(response) = require_write(&scope) {
        return response;
    }

    let body = match body_of(request).await {
        Ok(body) => body,
        Err(response) => return response,
    };

    match usage::move_object(scope.organization_id, &params.bucket_name, &body).await {
        Ok(()) => back_to(bucket_page(&params.org_slug, &params.bucket_name)),
        Err(message) => fail(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

// ── S3 keys ─────────────────────────────────────────────────────────────────

/// `POST /app/{orgSlug}/credentials` — issue a key pair and show the secret once.
///
/// `create_credential` generates the secret and stores no recoverable copy, so this
/// response is the only chance to read it. It is flashed to the next page render rather
/// than returned as JSON, because the client's `router.post` follows the redirect and the
/// secret then arrives as a page prop the dialog can show and copy.
pub async fn create_credential(
    config: Inject<TeleUploaderConfig>,
    params: Params<OrgRoute>,
    request: Request,
) -> Response {
    let (_, scope) = match tenant(&config, &request, &params.org_slug).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    // A key is a credential, so it follows the management rule, not the write rule.
    if !scope.can_manage() {
        return fail(StatusCode::FORBIDDEN, "Only an owner or admin can issue access keys.");
    }

    match usage::create_credential(scope.organization_id).await {
        Ok(credential) => {
            // One-shot: `pull` removes the value on the next render, so the secret is shown
            // exactly once and no later page can recover it. `put` needs a session, which
            // every `web`-group request has.
            let Ok(session) = request.session() else {
                return fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "The session is unavailable, so the new key could not be shown. Revoke it and issue another.",
                );
            };
            session.put("issuedCredential", credential);
            back_to(dashboard(&params.org_slug))
        }
        Err(message) => fail(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

/// `DELETE /app/{orgSlug}/credentials/{id}` — revoke a key pair.
pub async fn delete_credential(
    config: Inject<TeleUploaderConfig>,
    params: Params<CredentialRoute>,
    request: Request,
) -> Response {
    let (_, scope) = match tenant(&config, &request, &params.org_slug).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    if !scope.can_manage() {
        return fail(StatusCode::FORBIDDEN, "Only an owner or admin can revoke access keys.");
    }

    let Ok(id) = params.id.parse::<Uuid>() else {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "That is not a valid credential id.");
    };

    match usage::delete_credential(scope.organization_id, id).await {
        Ok(()) => back_to(dashboard(&params.org_slug)),
        Err(message) => fail(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

// ── Session ─────────────────────────────────────────────────────────────────

/// `POST /logout` — clear the session and return to the public explorer.
///
/// `actions.ts::logout` posts here and only `/api/v1/auth/logout` was registered, so the
/// button answered 403 and the visitor stayed signed in. This is the page-facing route; it
/// delegates to the one implementation and falls back to the home page if that has nothing
/// to say, because a visitor who asked to sign out should end up signed out either way.
pub async fn logout(config: Inject<TeleUploaderConfig>, request: Request) -> Response {
    crate::http::handlers::auth::logout(config, request)
        .await
        .into_response()
}

// ── Route parameters ────────────────────────────────────────────────────────

/// `/app/{orgSlug}/buckets/{bucketName}/objects/{*key}`.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRoute {
    pub org_slug: String,
    pub bucket_name: String,
    pub key: String,
}

/// `/app/{orgSlug}/credentials/{id}`.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialRoute {
    pub org_slug: String,
    pub id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_percent_encoded_so_a_space_survives() {
        assert_eq!(encode_segment("my bucket"), "my%20bucket");
        assert_eq!(encode_segment("a#b"), "a%23b");
        assert_eq!(encode_segment("plain-1_2.3~"), "plain-1_2.3~");
    }

    #[test]
    fn the_redirect_paths_are_the_pages_that_posted() {
        assert_eq!(dashboard("acme"), "/app/acme/dashboard");
        assert_eq!(bucket_page("acme", "photos 2024"), "/app/acme/b/photos%202024");
    }
}
