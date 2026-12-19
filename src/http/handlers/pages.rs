//! The Inertia page handlers.
//!
//! Each function here renders one page component with the props that component needs. This
//! is the framework's own full-stack path: the server decides what a page sees, Inertia
//! carries it to the component, and a navigation is an XHR that returns a page object
//! rather than a whole document.
//!
//! ## Why the pages are separate handlers rather than one dispatcher
//!
//! The previous design had a single `/api/v1/*` dispatcher because a JSON API has no
//! opinion about which URL is a page. Inertia does: a page is identified by its route, and
//! a handler that renders one page is what makes the route table readable. One page, one
//! handler.
//!
//! ## Tenant resolution happens here, not in the browser
//!
//! A `{orgSlug}` in the URL is user input. Each page resolves it against the caller's own
//! memberships and answers 404 for a slug they do not belong to — not 403, which would
//! confirm that another tenant's organization exists.

use laravel::http::Redirect;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::routing::Params;
use serde::Deserialize;
use serde_json::json;

use crate::config::TeleUploaderConfig;
use crate::http::middleware::auth::{get_authenticated_caller, resolve_caller_organization};

/// The `/app/{orgSlug}/…` route parameters.
///
/// `rename_all = "camelCase"` is load-bearing: the parameter names are declared in the route
/// as `{orgSlug}`, and a struct field must match that name exactly. Without the rename,
/// deserialization looks for `org_slug`, finds no such parameter, and the framework answers
/// 500 ("the route's parameters don't fit the handler's `Params`: missing field `org_slug`").
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgRoute {
    pub org_slug: String,
}

/// The `/app/{orgSlug}/b/{bucketName}` route parameters. Same naming rule as `OrgRoute`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketRoute {
    pub org_slug: String,
    pub bucket_name: String,
}

/// `GET /` — the public file explorer.
///
/// Open to anyone: this is the page a visitor lands on, and it lists the files shared
/// publicly. A signed-in visitor sees the same page with the account controls in the shell,
/// because the shell reads `auth` from the shared props.
pub async fn home(request: Request) -> laravel::Result<Page> {
    // The container holds `TeleUploaderSection`, not the inner config; asking for the inner
    // type directly panics. See the same lookup in `handle_inertia_requests`.
    let config = laravel::config()
        .section::<crate::config::teleuploader::TeleUploaderSection>()
        .config
        .clone()
        .ok_or_else(|| laravel::Error::msg("The application configuration is unavailable."))?;

    let files = crate::services::usage::public_files()
        .await
        .map_err(laravel::Error::msg)?;

    let signed_in = get_authenticated_caller(&config, &request).await.is_some();

    Ok(inertia::render(
        "Home",
        props! {
            files,
            signedIn => signed_in,
        },
    ))
}

/// `GET /` — the S3 service endpoint when the request is signed, the public file explorer
/// otherwise.
///
/// S3's service-level ListBuckets is `GET /`, the same path the dashboard's entry point
/// uses. [`carries_s3_signature`](crate::http::s3::carries_s3_signature) tells the two
/// apart: a request carrying a SigV4 signature — the `Authorization` header form or a
/// presigned `X-Amz-Signature` query — is the S3 handler's, anything else is the page.
/// Without this the page route won, so `list_buckets` parsed the explorer's HTML and
/// reported a 500 (aws-cli) or an XML parse error (rclone).
pub async fn root(
    config: Inject<TeleUploaderConfig>,
    pool: Inject<crate::services::telegram::BotPool>,
    request: Request,
) -> Response {
    if crate::http::s3::carries_s3_signature(&request) {
        return crate::http::handlers::s3::dispatch(config, pool, request).await;
    }

    home(request).await.into_response()
}

/// `GET /upload` — the public uploader on a page of its own.
///
/// The same component the explorer embeds, given a URL. The uploader is public — no session,
/// no key — so the page needs no tenant and no sign-in check; `signedIn` only changes the
/// sentence above the dropzone.
pub async fn upload(config: Inject<TeleUploaderConfig>, request: Request) -> laravel::Result<Page> {
    let signed_in = get_authenticated_caller(&config, &request).await.is_some();

    Ok(inertia::render("Upload", props! { signedIn => signed_in }))
}

/// `GET /login` — sign-in.
///
/// Renders the page; the button is an anchor to the OAuth start route, which sets a cookie
/// and redirects to Google. A client-side visit could not do that.
pub async fn login() -> Page {
    inertia::render("Login", ())
}

/// `GET /app/{orgSlug}/dashboard` — storage totals, per-bucket usage, S3 access, credentials.
///
/// Answers `Response` rather than `Page` because a page behind a sign-in has two legitimate
/// outcomes: the page, or a redirect to sign-in. A redirect is a RESPONSE, not an error —
/// `abort(302)` produces a bare 302 with no `Location` header, the browser stays put, and
/// the visitor sees nothing.
pub async fn dashboard(
    config: Inject<TeleUploaderConfig>,
    params: Params<OrgRoute>,
    request: Request,
) -> laravel::Result<Response> {
    let Some((organization_id, organization)) = resolve_tenant(&config, &request, &params.org_slug).await? else {
        return Ok(Redirect::to("/app/login").into_response());
    };

    let org_name = organization
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&params.org_slug);
    laravel::head::merge(crate::http::head::dashboard_head(org_name));

    let usage = crate::services::usage::storage_usage(organization_id)
        .await
        .map_err(laravel::Error::msg)?;

    let endpoint = json!({
        "endpoint": config.base_url.trim_end_matches('/'),
        "region": config.s3_default_region,
        "pathStyle": true,
    });

    let credentials = crate::services::usage::list_credentials(organization_id)
        .await
        .map_err(laravel::Error::msg)?;

    // A key issued moments ago, shown once.
    //
    // `pull` removes the value as it reads it, so the secret reaches exactly one render and
    // is gone from the session afterwards. A page reload or a back-navigation shows nothing,
    // which is the point: the stored row has no recoverable secret.
    let issued_credential = request
        .session()
        .ok()
        .and_then(|session| session.pull::<serde_json::Value>("issuedCredential"));

    Ok(inertia::render(
        "Dashboard",
        props! {
            orgSlug => params.org_slug.clone(),
            organization,
            usage,
            endpoint,
            credentials,
            issued_credential,
        },
    )
    .into_response())
}

/// `GET /app/{orgSlug}/b/{bucketName}` — the bucket list and one bucket's objects.
/// Same page-or-redirect contract as `dashboard`.
pub async fn bucket(
    config: Inject<TeleUploaderConfig>,
    params: Params<BucketRoute>,
    request: Request,
) -> laravel::Result<Response> {
    let Some((organization_id, organization)) = resolve_tenant(&config, &request, &params.org_slug).await? else {
        return Ok(Redirect::to("/app/login").into_response());
    };

    let buckets = crate::services::usage::list_buckets(organization_id)
        .await
        .map_err(laravel::Error::msg)?;

    // A bucket name in the URL is user input too. Resolving it against the tenant's own
    // buckets is what makes a wrong name a 404 rather than an empty page that looks like an
    // empty bucket.
    let exists = buckets
        .iter()
        .any(|bucket| bucket.get("name").and_then(|v| v.as_str()) == Some(params.bucket_name.as_str()));

    if !exists {
        return Err(laravel::abort(StatusCode::NOT_FOUND));
    }

    let prefix = crate::http::s3::query_pairs(&request)
        .into_iter()
        .find(|(key, _)| key == "prefix")
        .map(|(_, value)| value)
        .unwrap_or_default();

    laravel::head::merge(crate::http::head::bucket_head(&params.bucket_name, &prefix));

    let objects = crate::services::usage::list_objects(organization_id, &params.bucket_name, &prefix, Some("/"))
        .await
        .map_err(laravel::Error::msg)?;

    Ok(inertia::render(
        "Bucket",
        props! {
            orgSlug => params.org_slug.clone(),
            bucketName => params.bucket_name.clone(),
            prefix,
            organization,
            buckets,
            objects,
        },
    )
    .into_response())
}

/// Resolves the tenant in the URL, proving membership.
///
/// `None` means "no session": the page exists but is behind a sign-in, so the caller answers
/// with a redirect. A slug the caller is not a member of is a 404 instead — never a 403,
/// which would confirm that another tenant's organization exists.
///
/// Returns the organization id and the organization's own summary — the slug and display
/// name — so the page can render a heading without a second query. The membership lookup
/// already joined `organizations`, so both come from the row it returned.
async fn resolve_tenant(
    config: &TeleUploaderConfig,
    request: &Request,
    slug: &str,
) -> laravel::Result<Option<(uuid::Uuid, serde_json::Value)>> {
    let Some(caller) = get_authenticated_caller(config, request).await else {
        return Ok(None);
    };

    let scope = resolve_caller_organization(&caller, Some(slug))
        .await
        .map_err(|error| match error.status {
            // A slug the caller is not a member of is a 404, not a 403: a 403 would confirm
            // that another tenant's organization exists.
            StatusCode::FORBIDDEN => laravel::abort(StatusCode::NOT_FOUND),
            _ => laravel::Error::msg(error.message),
        })?;

    let organization = json!({
        "id": scope.organization_id.to_string(),
        "name": scope.name,
        "slug": slug,
        "role": scope.role,
    });

    Ok(Some((scope.organization_id, organization)))
}
