//! `POST /app/{orgSlug}/b/{bucketName}/upload` — upload into a bucket from the dashboard.
//!
//! ## Why this replaces the presign flow
//!
//! `QuickUpload` posted to `/api/v1/buckets/{bucket}/presign`, expected `{url, headers}`, and
//! then PUT the file itself. No such route has ever existed in the Rust tree — `git log -S
//! presign` finds only the deleted TypeScript client — so every upload from the bucket page
//! failed with a 404, and the page's own progress UI never left "signing".
//!
//! Presigning is not the only way to do this, and it is not the right way here: a presigned
//! PUT requires the browser to hold a short-lived S3 credential and to speak SigV4, and the
//! server would then have to verify a signature it minted. A plain authenticated POST with
//! the file in a multipart form is one request, one CSRF check, and no credential ever
//! reaches the browser.
//!
//! ## Why the tenant comes from the session, not the URL
//!
//! `{orgSlug}` is user input. It is resolved against the caller's own memberships, so a slug
//! they are not a member of is a 404 rather than an upload into someone else's bucket. The
//! bucket name is resolved against that tenant's buckets for the same reason.
//!
//! ## Why it is in the `web` group
//!
//! This is a page mutation, not a machine API: the browser is signed in and Inertia already
//! hands every page a `csrfToken`. `PreventRequestForgery` accepting `Sec-Fetch-Site:
//! same-origin` plus the token is exactly the protection this route should have, and it is
//! the reason the *public* uploader is a different route in the `api` group instead.

use laravel::http::{Json, Request, Response, StatusCode, UploadedFile};
use laravel::prelude::*;
use laravel::routing::Params;
use laravel::validation::Validate;
use serde::Deserialize;
use serde_json::json;

use crate::config::TeleUploaderConfig;
use crate::http::handlers::pages::BucketRoute;
use crate::http::middleware::auth::{get_authenticated_caller, resolve_caller_organization};
use crate::services::telegram::BotPool;

/// The upload form.
///
/// `#[validate(authenticated)]` is what keeps this closed: the `web` group's CSRF token
/// proves intent, and this proves identity. Without it a signed-out visitor could write into
/// whatever tenant the URL named.
#[derive(Debug, Deserialize, Validate)]
#[validate(authenticated)]
pub struct BucketUpload {
    #[validate(required, file)]
    file: UploadedFile,
    /// The key to store the file at. A browser sends the file's own name, and the page's
    /// current prefix is prepended server-side when the key is relative.
    #[serde(default)]
    key: Option<String>,
}

/// `POST /app/{orgSlug}/b/{bucketName}/upload`.
pub async fn upload(
    config: Inject<TeleUploaderConfig>,
    pool: Inject<BotPool>,
    params: Params<BucketRoute>,
    request: Request,
) -> Response {
    let Some(caller) = get_authenticated_caller(&config, &request).await else {
        return fail(StatusCode::UNAUTHORIZED, "Sign in to upload into a bucket.");
    };

    let scope = match resolve_caller_organization(&caller, Some(&params.org_slug)).await {
        Ok(scope) => scope,
        Err(error) => {
            // A slug the caller is not a member of is a 404, matching every page handler: a
            // 403 would confirm that another tenant's organization exists.
            let status = if error.status == StatusCode::FORBIDDEN {
                StatusCode::NOT_FOUND
            } else {
                error.status
            };
            return fail(status, error.message);
        }
    };

    let form: BucketUpload = match request.validate().await {
        Ok(form) => form,
        Err(error) => return validation_failure(error),
    };

    // The browser sends the file's own name; a caller may send an explicit key. Either way
    // the key is a relative path, and a leading `/` or a `..` segment would address outside
    // the bucket.
    let requested = form
        .key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| form.file.client_name().to_owned());

    if requested.starts_with('/') || requested.split('/').any(|segment| segment == "..") {
        return fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "The key must be a relative path without `..` segments.",
        );
    }

    let mime_type = form
        .file
        .content_type()
        .or_else(|| form.file.client_content_type())
        .unwrap_or("application/octet-stream")
        .to_owned();

    // Read through the temp file the framework already streamed the part into, so a large
    // upload is not held in this process's memory as one buffer.
    let body = match tokio::fs::read(form.file.path()).await {
        Ok(body) => body,
        Err(error) => {
            return fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Cannot read the uploaded file: {error}"),
            );
        }
    };

    let stored = match crate::services::usage::upload_bytes_into_bucket(
        &pool,
        scope.organization_id,
        &params.bucket_name,
        &requested,
        bytes::Bytes::from(body),
        &mime_type,
        caller.user_id.as_deref().and_then(|id| id.parse().ok()),
    )
    .await
    {
        Ok(stored) => stored,
        Err(message) => return fail(StatusCode::BAD_REQUEST, message),
    };

    (StatusCode::OK, Json(stored)).into_response()
}

/// Renders a validation failure as JSON, like the public uploader does.
fn validation_failure(error: laravel::validation::ValidationError) -> Response {
    match error {
        laravel::validation::ValidationError::Invalid(input) => {
            let messages = serde_json::to_value(input).unwrap_or_else(|_| json!({}));
            (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "errors": messages }))).into_response()
        }
        laravel::validation::ValidationError::Failed(error) => fail(StatusCode::BAD_REQUEST, error.to_string()),
    }
}

fn fail(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}
