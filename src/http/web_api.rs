//! The dashboard's JSON API: `/api/v1/*`.
//!
//! ## Why one dispatcher rather than sixteen routes
//!
//! The TypeScript service mounted a single handler on `/api/v1/*` and dispatched on the
//! segments. Two behaviours there are load-bearing and are preserved exactly:
//!
//! * **Tenant resolution is per caller.** The scope comes from who is asking — an explicit
//!   `?org=<slug>` the caller is a member of, otherwise their own organization. A slug they
//!   are not a member of is a 403, never a silent fallback to their own organization, which
//!   would show the wrong files and make a denied request look successful.
//! * **The object catch-all is last.** `DELETE /api/v1/buckets/{name}/{key+}` matches any
//!   three-segment path, so while it sat above the specific branches it swallowed every one
//!   of them: a `DELETE` against `/download/keepme.txt` or `/objects` deleted a file rather
//!   than serving the route the caller addressed. Order is the fix, and the reserved-segment
//!   guard is the belt to those braces so a future reordering cannot reintroduce it.
//!
//! ## Auth-disabled is a supported deployment
//!
//! With neither `ADMIN_API_TOKEN` nor Google credentials configured, the dashboard is
//! intentionally public and the surface falls back to the bootstrap organization. Answering
//! 401 there would make an open deployment serve nothing but denials.

use laravel::http::{Json, Request, Response, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::config::TeleUploaderConfig;
use crate::http::middleware::auth::{AuthenticatedCaller, get_authenticated_caller, resolve_caller_organization};

/// The root segments that are endpoints of their own.
///
/// A `DELETE` against a bucket whose key starts with one of these must not be read as an
/// object delete — that was the shadowing bug, and this is the guard that survives a
/// reordering.
const RESERVED_ROOT_SEGMENTS: &[&str] = &["objects", "upload", "copy", "download", "move", "usage"];

/// Whether a path names a reserved sub-resource rather than an object key.
fn has_reserved_root_segment(parts: &[String]) -> bool {
    parts.len() >= 3 && RESERVED_ROOT_SEGMENTS.contains(&parts[2].as_str())
}

/// A JSON error body.
fn json_error(message: &str, status: StatusCode) -> Response {
    Response::new((status, Json(json!({ "error": message }))))
}

/// The resolved tenant a request acts on.
struct Scope {
    organization_id: Uuid,
    uploader_user_id: Option<Uuid>,
    caller: Option<AuthenticatedCaller>,
}

/// `GET/POST/PUT/DELETE /api/v1/*`.
pub async fn dispatch(request: Request) -> Response {
    let config = match request.extension::<TeleUploaderConfig>() {
        Some(config) => config.clone(),
        None => {
            return json_error(
                "The application configuration is unavailable.",
                StatusCode::INTERNAL_SERVER_ERROR,
            );
        }
    };

    let pathname = request.uri().path().to_owned();
    let pathname = pathname.strip_prefix("/api/v1").unwrap_or(&pathname).to_owned();
    let parts: Vec<String> = pathname
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    let method = request.method().as_str().to_owned();

    // The query string, needed for `?org=` and `?q=`.
    let query = crate::http::s3::query_pairs(&request);
    let param = |name: &str| -> Option<String> { query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()) };

    let caller = get_authenticated_caller(&config, &request).await;

    let scope = match caller {
        Some(caller) => {
            let requested_org = param("org");
            match resolve_caller_organization(&caller, requested_org.as_deref()).await {
                Ok(tenant) => Scope {
                    organization_id: tenant.organization_id,
                    uploader_user_id: caller.user_id.as_deref().and_then(|id| id.parse().ok()),
                    caller: Some(caller),
                },
                Err(error) => return json_error(&error.message, error.status),
            }
        }
        None => {
            // Auth is enabled and no credential arrived: a real 401. It must not fall open.
            if config.is_auth_enabled() {
                return json_error("Unauthorized", StatusCode::UNAUTHORIZED);
            }
            // Auth-disabled: the documented open deployment.
            match crate::http::s3::bootstrap_organization_for(&config).await {
                Some(organization_id) => Scope {
                    organization_id,
                    uploader_user_id: None,
                    caller: None,
                },
                None => {
                    return json_error(
                        "No organization is available. Run the migrations.",
                        StatusCode::SERVICE_UNAVAILABLE,
                    );
                }
            }
        }
    };

    dispatch_with_scope(request, &config, &parts, &method, &scope, param).await
}

/// Dispatches against a resolved scope.
async fn dispatch_with_scope(
    request: Request,
    config: &TeleUploaderConfig,
    parts: &[String],
    method: &str,
    scope: &Scope,
    param: impl Fn(&str) -> Option<String>,
) -> Response {
    let organization_id = scope.organization_id;

    // ── GET /organizations — the org switcher's data source ──
    //
    // Deliberately scoped to what the caller is a member of. There is no "list every
    // organization" route on purpose: one would be a cross-tenant directory.
    if parts.len() == 1 && parts[0] == "organizations" && method == "GET" {
        return match list_organizations_for(scope).await {
            Ok(organizations) => Response::new((StatusCode::OK, Json(json!({ "organizations": organizations })))),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    // ── GET /storage ──
    if parts.len() == 1 && parts[0] == "storage" && method == "GET" {
        return match crate::services::usage::storage_usage(organization_id).await {
            Ok(usage) => Response::new((StatusCode::OK, Json(usage))),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    // ── GET /storage/endpoint ──
    if parts.len() == 2 && parts[0] == "storage" && parts[1] == "endpoint" && method == "GET" {
        return Response::new((
            StatusCode::OK,
            Json(json!({
                "endpoint": config.base_url.trim_end_matches('/'),
                "region": "us-east-1",
                "pathStyle": true,
                "virtualHostedStyle": !config.s3_vhost_domains.is_empty(),
            })),
        ));
    }

    // ── GET /search?q=… ──
    if parts.len() == 1 && parts[0] == "search" && method == "GET" {
        let query = param("q").unwrap_or_default();
        return match crate::services::usage::search_objects(organization_id, &query).await {
            Ok(results) => Response::new((StatusCode::OK, Json(json!({ "results": results })))),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    // ── GET/POST /credentials, DELETE /credentials/{id} ──
    if parts.len() == 1 && parts[0] == "credentials" {
        if method == "GET" {
            return match crate::services::usage::list_credentials(organization_id).await {
                Ok(credentials) => Response::new((StatusCode::OK, Json(json!({ "credentials": credentials })))),
                Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
            };
        }
        if method == "POST" {
            return match crate::services::usage::create_credential(organization_id).await {
                Ok(credential) => Response::new((StatusCode::CREATED, Json(credential))),
                Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
            };
        }
    }

    if parts.len() == 2 && parts[0] == "credentials" && method == "DELETE" {
        let Ok(id) = parts[1].parse::<Uuid>() else {
            return json_error("Invalid credential id", StatusCode::BAD_REQUEST);
        };
        return match crate::services::usage::delete_credential(organization_id, id).await {
            Ok(()) => Response::new((StatusCode::NO_CONTENT, "")),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    // ── GET /buckets/{name}/usage ──
    if parts.len() == 3 && parts[0] == "buckets" && parts[2] == "usage" && method == "GET" {
        return match crate::services::usage::bucket_usage(organization_id, &parts[1]).await {
            Ok(usage) => Response::new((StatusCode::OK, Json(usage))),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    // ── POST /buckets/{name}/move ──
    if parts.len() == 3 && parts[0] == "buckets" && parts[2] == "move" && method == "POST" {
        let body = match crate::http::body::read_body(request).await {
            Ok(body) => body,
            Err(error) => {
                return json_error(
                    &format!("Cannot read the request body: {error}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        };

        return match crate::services::usage::move_object(organization_id, &parts[1], &body).await {
            Ok(()) => Response::new((StatusCode::OK, Json(json!({ "ok": true })))),
            Err(error) => json_error(&error, StatusCode::BAD_REQUEST),
        };
    }

    // ── GET/POST /buckets ──
    if parts.len() == 1 && parts[0] == "buckets" {
        if method == "GET" {
            return match crate::services::usage::list_buckets(organization_id).await {
                Ok(buckets) => Response::new((StatusCode::OK, Json(json!({ "buckets": buckets })))),
                Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
            };
        }
        if method == "POST" {
            let body = match crate::http::body::read_body(request).await {
                Ok(body) => body,
                Err(error) => {
                    return json_error(
                        &format!("Cannot read the request body: {error}"),
                        StatusCode::BAD_REQUEST,
                    );
                }
            };

            return match crate::services::usage::create_bucket(organization_id, &body).await {
                Ok(bucket) => Response::new((StatusCode::CREATED, Json(bucket))),
                Err(error) => json_error(&error, StatusCode::BAD_REQUEST),
            };
        }
    }

    // ── DELETE /buckets/{name} ──
    if parts.len() == 2 && parts[0] == "buckets" && method == "DELETE" {
        return match crate::services::usage::delete_bucket(organization_id, &parts[1]).await {
            Ok(()) => Response::new((StatusCode::NO_CONTENT, "")),
            Err(error) => json_error(&error, StatusCode::CONFLICT),
        };
    }

    // ── GET /buckets/{name}/objects ──
    if parts.len() == 3 && parts[0] == "buckets" && parts[2] == "objects" && method == "GET" {
        let prefix = param("prefix").unwrap_or_default();
        let delimiter = param("delimiter");
        return match crate::services::usage::list_objects(organization_id, &parts[1], &prefix, delimiter.as_deref())
            .await
        {
            Ok(objects) => Response::new((StatusCode::OK, Json(objects))),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    // ── POST /buckets/{name}/upload ──
    if parts.len() == 3 && parts[0] == "buckets" && parts[2] == "upload" && method == "POST" {
        let pool = match request.extension::<std::sync::Arc<crate::services::telegram::BotPool>>() {
            Some(pool) => std::sync::Arc::clone(pool),
            None => return json_error("The bot pool is unavailable.", StatusCode::INTERNAL_SERVER_ERROR),
        };

        return match crate::services::usage::upload_object(
            &pool,
            organization_id,
            &parts[1],
            request,
            scope.uploader_user_id,
        )
        .await
        {
            Ok(object) => Response::new((StatusCode::CREATED, Json(object))),
            Err(error) => json_error(&error, StatusCode::BAD_REQUEST),
        };
    }

    // ── POST /buckets/{name}/copy ──
    if parts.len() == 3 && parts[0] == "buckets" && parts[2] == "copy" && method == "POST" {
        let body = match crate::http::body::read_body(request).await {
            Ok(body) => body,
            Err(error) => {
                return json_error(
                    &format!("Cannot read the request body: {error}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        };

        return match crate::services::usage::copy_object(organization_id, &parts[1], &body).await {
            Ok(object) => Response::new((StatusCode::CREATED, Json(object))),
            Err(error) => json_error(&error, StatusCode::BAD_REQUEST),
        };
    }

    // ── GET /buckets/{name}/download/{key+} ──
    if parts.len() >= 4 && parts[0] == "buckets" && parts[2] == "download" && method == "GET" {
        let key = parts[3..].join("/");
        let pool = match request.extension::<std::sync::Arc<crate::services::telegram::BotPool>>() {
            Some(pool) => std::sync::Arc::clone(pool),
            None => return json_error("The bot pool is unavailable.", StatusCode::INTERNAL_SERVER_ERROR),
        };

        return match crate::services::usage::download_object(&pool, organization_id, &parts[1], &key).await {
            Ok(response) => response,
            Err(error) => json_error(&error, StatusCode::NOT_FOUND),
        };
    }

    // ── DELETE /buckets/{name}/{key+} — the object catch-all ──
    //
    // MUST BE LAST. It matches any three-segment path, so above the specific branches it
    // swallowed every one of them. The reserved-segment guard keeps that from coming back
    // if a future branch is reordered above this line.
    if parts.len() >= 3 && parts[0] == "buckets" && method == "DELETE" && !has_reserved_root_segment(parts) {
        let key = parts[2..].join("/");
        return match crate::services::usage::delete_object(organization_id, &parts[1], &key).await {
            Ok(()) => Response::new((StatusCode::NO_CONTENT, "")),
            Err(error) => json_error(&error, StatusCode::INTERNAL_SERVER_ERROR),
        };
    }

    json_error("Not found", StatusCode::NOT_FOUND)
}

/// The organizations the caller is a member of.
async fn list_organizations_for(scope: &Scope) -> Result<Vec<Value>, String> {
    let Some(caller) = &scope.caller else {
        // Auth disabled: the bootstrap organization is the only tenant.
        return crate::services::usage::bootstrap_organization_summary()
            .await
            .map(|summary| vec![summary]);
    };

    let Some(user_id) = caller.user_id.as_deref().and_then(|id| id.parse::<Uuid>().ok()) else {
        return crate::services::usage::bootstrap_organization_summary()
            .await
            .map(|summary| vec![summary]);
    };

    crate::services::usage::organizations_for_user(user_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(path: &str) -> Vec<String> {
        path.split('/').filter(|s| !s.is_empty()).map(str::to_owned).collect()
    }

    #[test]
    fn a_reserved_sub_resource_is_recognised() {
        assert!(has_reserved_root_segment(&parts("buckets/assets/objects")));
        assert!(has_reserved_root_segment(&parts("buckets/assets/download/a.txt")));
        assert!(has_reserved_root_segment(&parts("buckets/assets/upload")));
    }

    #[test]
    fn an_object_key_is_not_reserved() {
        assert!(!has_reserved_root_segment(&parts("buckets/assets/logo.png")));
        assert!(!has_reserved_root_segment(&parts("buckets/assets/img/logo.png")));
        // A two-segment path is a bucket, not an object.
        assert!(!has_reserved_root_segment(&parts("buckets/assets")));
    }

    #[test]
    fn a_key_named_like_a_reserved_word_is_still_reserved_at_the_root() {
        // This is the shadowing case: a DELETE against `/objects` must not delete an object
        // called `objects`.
        assert!(has_reserved_root_segment(&parts("buckets/b/objects")));
        // But the same word deeper in a key is a normal key.
        assert!(!has_reserved_root_segment(&parts("buckets/b/folder/objects")));
    }
}
