//! S3 operations, dispatched by method and path shape.
//!
//! Every function here is scoped by the organization resolved from the signing access key.
//! A bucket lookup therefore always takes both the organization and the name: bucket names
//! are unique per organization, not globally, so a lookup by name alone would reach another
//! tenant's bucket.

use laravel::http::{Request, Response, StatusCode};
use laravel::model::{create, update};
use uuid::Uuid;

use crate::http::s3_error::S3Error;
use crate::http::s3_headers;
use crate::models::bucket::Bucket;
use crate::models::file::File;
use crate::models::multipart_part::MultipartPart;
use crate::models::multipart_upload::{MultipartUpload, STATUS_IN_PROGRESS};
use crate::services::telegram::BotPool;
use crate::support::xml::{self, CompletePart, ListedObject, ListedPart, ListedUpload};

/// What every operation needs: the tenant, the request id, and the bot pool.
pub struct S3Context {
    pub organization_id: Uuid,
    pub request_id: String,
    pub region: String,
    pub pool: std::sync::Arc<BotPool>,
}

impl S3Context {
    /// Wraps a body in a response carrying the S3 headers.
    pub fn respond(&self, status: StatusCode, body: String, content_type: &str) -> Response {
        let mut response = Response::new((status, body));
        for (name, value) in s3_headers::base_headers(&self.request_id) {
            response = response.with_header(name, value);
        }
        response.with_header("content-type", content_type.to_owned())
    }

    /// An XML response.
    pub fn xml(&self, status: StatusCode, body: String) -> Response {
        self.respond(status, body, "application/xml")
    }

    /// A response with no body.
    pub fn empty(&self, status: StatusCode) -> Response {
        let mut response = Response::new((status, ""));
        for (name, value) in s3_headers::base_headers(&self.request_id) {
            response = response.with_header(name, value);
        }
        response
    }
}

/// A query parameter's value.
fn param<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
    query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Whether a query parameter is present, regardless of its value.
fn has(query: &[(String, String)], name: &str) -> bool {
    query.iter().any(|(k, _)| k == name)
}

/// A header's value, case-insensitively.
fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Loads a bucket, refusing when it does not belong to the organization.
pub async fn find_bucket(organization_id: Uuid, name: &str) -> Result<Bucket, S3Error> {
    Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .filter(Bucket::name.eq(name))
        .first()
        .await
        .ok()
        .flatten()
        .ok_or_else(|| S3Error::no_such_bucket(name, format!("/{name}")))
}

/// Validates an S3 bucket name.
///
/// The rules are the ones S3 enforces, because a client that passes them here and is refused
/// elsewhere learns nothing. Uppercase, underscores, a leading or trailing hyphen, a leading
/// `xn--`, and the reserved suffixes are all refused.
pub fn validate_bucket_name(name: &str) -> Result<(), S3Error> {
    let invalid = |reason: &str| S3Error::invalid_bucket_name(name, format!("/{name}: {reason}"));

    if name.len() < 3 || name.len() > 63 {
        return Err(invalid("must be between 3 and 63 characters"));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
    {
        return Err(invalid("may contain only lowercase letters, digits, dots and hyphens"));
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err(invalid("must not start or end with a hyphen"));
    }
    if name.starts_with('.') || name.ends_with('.') {
        return Err(invalid("must not start or end with a dot"));
    }
    if name.starts_with("xn--") || name.ends_with("-s3alias") || name.ends_with("--ol-s3") {
        return Err(invalid("is a reserved name"));
    }
    // An adjacent dot-hyphen pair makes the name ambiguous in a virtual-hosted URL.
    if name.contains(".-") || name.contains("-.") {
        return Err(invalid("must not contain an adjacent dot and hyphen"));
    }
    if name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(invalid("must not be formatted as an IP address"));
    }

    Ok(())
}

/// Dispatches one authenticated S3 request.
pub async fn dispatch(
    context: &S3Context,
    request: Request,
    bucket: Option<&str>,
    key: Option<&str>,
    query: &[(String, String)],
    headers: &[(String, String)],
) -> Result<Response, S3Error> {
    // Copied out because `request` is moved into the per-method handlers below.
    let method: &'static str = match request.method().as_str() {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "PUT" => "PUT",
        "POST" => "POST",
        "DELETE" => "DELETE",
        _ => "OTHER",
    };

    // ── Service level: list buckets ──
    let Some(bucket) = bucket else {
        if method == "GET" {
            return list_buckets(context).await;
        }
        return Err(method_not_allowed("/"));
    };

    // ── Bucket level ──
    let Some(key) = key else {
        return dispatch_bucket(context, request, bucket, method, query, headers).await;
    };

    // ── Object level: multipart first, because those parameters change the meaning ──
    if has(query, "uploads") && method == "POST" {
        return create_multipart_upload(context, bucket, key, headers).await;
    }
    if has(query, "uploadId") {
        let Some(upload_id) = param(query, "uploadId") else {
            return Err(S3Error::invalid_argument(
                "uploadId is required",
                format!("/{bucket}/{key}"),
            ));
        };

        if has(query, "partNumber") && method == "PUT" {
            return upload_part(context, request, bucket, key, upload_id, query, headers).await;
        }
        if method == "POST" {
            let resource = format!("/{bucket}/{key}");
            let body = read_body_text(request, headers, &resource).await?;
            return complete_multipart_upload(context, bucket, key, upload_id, &body).await;
        }
        if method == "DELETE" {
            return abort_multipart_upload(context, bucket, key, upload_id).await;
        }
        if method == "GET" {
            return list_parts(context, bucket, key, upload_id, query).await;
        }
    }

    match method {
        "GET" => get_object(context, bucket, key, headers).await,
        "HEAD" => head_object(context, bucket, key).await,
        "PUT" => put_object(context, request, bucket, key, headers).await,
        "DELETE" => delete_object(context, bucket, key).await,
        _ => Err(method_not_allowed(&format!("/{bucket}/{key}"))),
    }
}

fn method_not_allowed(resource: &str) -> S3Error {
    S3Error::new(
        "MethodNotAllowed",
        "The specified method is not allowed against this resource.",
        StatusCode::METHOD_NOT_ALLOWED,
        resource,
    )
}

/// Bucket-level operations.
async fn dispatch_bucket(
    context: &S3Context,
    request: Request,
    bucket: &str,
    method: &str,
    query: &[(String, String)],
    headers: &[(String, String)],
) -> Result<Response, S3Error> {
    match method {
        "GET" => {
            if has(query, "versioning") {
                // Versioning is not implemented, and an empty configuration is the honest
                // answer: it says "unversioned" rather than failing a client that asks.
                find_bucket(context.organization_id, bucket).await?;
                return Ok(context.xml(StatusCode::OK, xml::bucket_versioning_configuration_xml()));
            }
            if has(query, "uploads") {
                return list_multipart_uploads(context, bucket, query).await;
            }
            if param(query, "list-type") == Some("2") {
                return list_objects_v2(context, bucket, query).await;
            }
            list_objects_v1(context, bucket, query).await
        }
        "PUT" => create_bucket(context, bucket).await,
        "HEAD" => head_bucket(context, bucket).await,
        "DELETE" => delete_bucket(context, bucket).await,
        "POST" => {
            if has(query, "delete") {
                let resource = format!("/{bucket}");
                let body = read_body_text(request, headers, &resource).await?;
                return delete_objects(context, bucket, &body).await;
            }
            if has(query, "tagging") {
                // Tagging is accepted and ignored: a client that sets tags must not fail,
                // and nothing here reads them.
                find_bucket(context.organization_id, bucket).await?;
                return Ok(context.empty(StatusCode::NO_CONTENT));
            }
            Err(method_not_allowed(&format!("/{bucket}")))
        }
        _ => Err(method_not_allowed(&format!("/{bucket}"))),
    }
}

/// Reads a request body as UTF-8 text.
///
/// These bodies are small XML documents (a delete list, a complete-multipart list), so
/// buffering is correct. Object bodies never come through here.
async fn read_body_text(request: Request, headers: &[(String, String)], resource: &str) -> Result<String, S3Error> {
    let bytes = crate::http::body::read_body(request)
        .await
        .map_err(|e| S3Error::invalid_argument(format!("cannot read the request body: {e}"), resource))?;

    verify_body(&bytes, headers, resource)?;

    String::from_utf8(bytes).map_err(|_| S3Error::malformed_xml(resource))
}

/// Refuses a body that does not hash to what the client signed.
///
/// `x-amz-content-sha256` is part of the canonical request, so the signature proves WHO sent
/// these headers; comparing the body against it is what proves the bytes arrived unaltered.
/// The signature check documented this as the second half of the contract and nothing ever
/// called it, so a truncated or corrupted PUT was stored under the right key with the wrong
/// content and answered `200`, which is the one outcome a storage service must never produce.
///
/// A presigned upload signs `UNSIGNED-PAYLOAD` and claims no hash, so there is nothing to
/// compare and nothing to refuse.
fn verify_body(body: &[u8], headers: &[(String, String)], resource: &str) -> Result<(), S3Error> {
    use sha2::Digest;

    let digest = hex::encode(sha2::Sha256::digest(body));

    match crate::support::s3_signing::verify_body_hash(&digest, headers) {
        Some(_) => Err(S3Error::bad_digest(resource)),
        None => Ok(()),
    }
}

/// `GET /` — the buckets in the caller's organization.
async fn list_buckets(context: &S3Context) -> Result<Response, S3Error> {
    let buckets = Bucket::query()
        .filter(Bucket::organization_id.eq(context.organization_id))
        .order_by(Bucket::name.asc())
        .get()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), "/"))?;

    let entries: Vec<(String, chrono::DateTime<chrono::Utc>)> = buckets
        .into_iter()
        .map(|bucket| (bucket.name, crate::support::time::to_utc_or_now(bucket.created_at)))
        .collect();

    Ok(context.xml(StatusCode::OK, xml::list_buckets_xml(&entries)))
}

/// `PUT /{bucket}` — creates a bucket.
async fn create_bucket(context: &S3Context, bucket: &str) -> Result<Response, S3Error> {
    validate_bucket_name(bucket)?;

    // A bucket name is unique per organization. Creating one that already exists is a
    // conflict rather than a silent success, because the client cannot tell the difference
    // and would assume it owns a bucket it does not.
    if find_bucket(context.organization_id, bucket).await.is_ok() {
        return Err(S3Error::bucket_already_exists(bucket, format!("/{bucket}")));
    }

    create!(Bucket {
        name: bucket,
        organization_id: context.organization_id,
    })
    .await
    .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;

    Ok(context.empty(StatusCode::OK))
}

/// `HEAD /{bucket}` — whether the bucket exists and is reachable.
async fn head_bucket(context: &S3Context, bucket: &str) -> Result<Response, S3Error> {
    find_bucket(context.organization_id, bucket).await?;
    Ok(context.empty(StatusCode::OK))
}

/// `DELETE /{bucket}` — removes an empty bucket.
async fn delete_bucket(context: &S3Context, bucket: &str) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    // A bucket holding objects cannot be deleted: S3 refuses, and silently deleting the
    // contents would destroy data the client did not ask to lose.
    let object_count = File::query()
        .filter(File::bucket_id.eq(found.id))
        .filter(File::is_deleted.eq(false))
        .count()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;

    if object_count > 0 {
        return Err(S3Error::bucket_not_empty(bucket, format!("/{bucket}")));
    }

    // THE BUCKET'S OWN ROWS GO FIRST.
    //
    // `files.bucket_id`, `multipart_uploads.bucket_id` and `multipart_parts.upload_id` all
    // carry foreign keys into this bucket, so a bare `DELETE FROM buckets` failed with
    // `update or delete on table "buckets" violates foreign key constraint
    // files_bucket_id_fkey` — reported to the client as InternalError.
    //
    // The emptiness check above is on LIVE objects (`is_deleted = false`). A soft-deleted
    // row still holds the foreign key, so a bucket that once held objects and had them all
    // deleted could never be removed: exactly the case the probe hit, where delete_object
    // succeeded and delete_bucket then failed.
    //
    // Deleting those rows is correct here rather than destructive: the objects were already
    // deleted by the client, the bucket is being deleted, and the Telegram copies are
    // unreferenced from this point on. The alternative — refusing — would leave a bucket that
    // cannot be removed by any sequence of S3 calls.
    // The query builder has no subquery support, so the upload ids are read first and the
    // parts deleted by key. One round trip more, and it keeps the delete inside the same
    // tenant's bucket.
    let upload_ids: Vec<String> = MultipartUpload::query()
        .filter(MultipartUpload::bucket_id.eq(found.id))
        .get()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?
        .into_iter()
        .map(|upload| upload.upload_id)
        .collect();

    for upload_id in &upload_ids {
        MultipartPart::query()
            .filter(MultipartPart::upload_id.eq(upload_id))
            .delete()
            .await
            .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;
    }

    MultipartUpload::query()
        .filter(MultipartUpload::bucket_id.eq(found.id))
        .delete()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;

    File::query()
        .filter(File::bucket_id.eq(found.id))
        .delete()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;

    Bucket::query()
        .filter(Bucket::id.eq(found.id))
        .filter(Bucket::organization_id.eq(context.organization_id))
        .delete()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;

    Ok(context.empty(StatusCode::NO_CONTENT))
}

/// Reads `max-keys`, clamped to a sane window.
fn max_keys(query: &[(String, String)]) -> i64 {
    param(query, "max-keys")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v >= 0)
        .map(|v| v.min(1000))
        .unwrap_or(1000)
}

/// The `encoding-type` parameter, when it is the only value S3 accepts.
fn encoding_type(query: &[(String, String)]) -> Option<&str> {
    param(query, "encoding-type").filter(|v| *v == "url")
}

/// `GET /{bucket}` — ListObjects v1.
async fn list_objects_v1(context: &S3Context, bucket: &str, query: &[(String, String)]) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    let prefix = param(query, "prefix").unwrap_or("");
    let delimiter = param(query, "delimiter");
    let marker = param(query, "marker");
    let limit = max_keys(query);
    let encoding = encoding_type(query);

    let rows = list_rows(found.id, prefix, delimiter, marker, limit).await?;

    let objects: Vec<ListedObject<'_>> = rows
        .objects
        .iter()
        .map(|row| ListedObject {
            key: &row.key,
            size_bytes: row.size_bytes,
            etag: &row.etag,
            last_modified: row.last_modified,
            mime_type: &row.mime_type,
        })
        .collect();

    let next_marker = rows.next_marker.clone();

    Ok(context.xml(
        StatusCode::OK,
        xml::list_bucket_result_xml(
            bucket,
            &objects,
            &rows.prefixes,
            rows.is_truncated,
            marker,
            limit,
            prefix,
            delimiter,
            next_marker.as_deref(),
            encoding,
        ),
    ))
}

/// `GET /{bucket}?list-type=2` — ListObjects v2.
async fn list_objects_v2(context: &S3Context, bucket: &str, query: &[(String, String)]) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    let prefix = param(query, "prefix").unwrap_or("");
    let delimiter = param(query, "delimiter");
    let start_after = param(query, "start-after");
    let continuation = param(query, "continuation-token");
    let limit = max_keys(query);
    let encoding = encoding_type(query);

    // The continuation token is the last key of the previous page, which makes the listing
    // stable without a server-side cursor.
    let after = continuation.or(start_after);

    let rows = list_rows(found.id, prefix, delimiter, after, limit).await?;

    let objects: Vec<ListedObject<'_>> = rows
        .objects
        .iter()
        .map(|row| ListedObject {
            key: &row.key,
            size_bytes: row.size_bytes,
            etag: &row.etag,
            last_modified: row.last_modified,
            mime_type: &row.mime_type,
        })
        .collect();

    let next_token = rows.next_marker.clone();
    // `KeyCount` counts every entry the response carries, prefixes included.
    let key_count = (objects.len() + rows.prefixes.len()) as i64;

    Ok(context.xml(
        StatusCode::OK,
        xml::list_bucket_v2_result_xml(
            bucket,
            &objects,
            &rows.prefixes,
            rows.is_truncated,
            limit,
            prefix,
            delimiter,
            continuation,
            next_token.as_deref(),
            key_count,
            encoding,
        ),
    ))
}

/// One row of a listing.
struct ListingRow {
    key: String,
    size_bytes: i64,
    etag: String,
    last_modified: chrono::DateTime<chrono::Utc>,
    mime_type: String,
}

/// The result of a listing query.
struct ListingRows {
    objects: Vec<ListingRow>,
    prefixes: Vec<String>,
    is_truncated: bool,
    /// The last key this page consumed, which the client resumes after. `None` when the
    /// listing is complete: a token for a finished listing makes a client ask again forever.
    next_marker: Option<String>,
}

/// Runs a listing query.
///
/// A delimiter groups keys sharing a prefix up to the delimiter into `CommonPrefixes`, which
/// is how a client renders a directory tree.
async fn list_rows(
    bucket_id: Uuid,
    prefix: &str,
    delimiter: Option<&str>,
    after: Option<&str>,
    limit: i64,
) -> Result<ListingRows, S3Error> {
    let resource = format!("/{bucket_id}");

    // Fetch one extra row: a page can only be known to be complete by failing to fill it.
    let fetch_limit = limit.saturating_add(1).max(1) as u64;

    let mut query = File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::is_deleted.eq(false))
        .filter(File::s3_key.like(format!("{}%", crate::support::sql::escape_like(prefix))));

    if let Some(after) = after.filter(|a| !a.is_empty()) {
        query = query.filter(File::s3_key.gt(after));
    }

    let rows = query
        .order_by(File::s3_key.asc())
        .limit(fetch_limit)
        .get()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), resource))?;

    let candidates: Vec<ListingRow> = rows
        .into_iter()
        .filter_map(|row| {
            let key = row.s3_key.clone()?;
            Some(ListingRow {
                key,
                size_bytes: row.size_bytes,
                // The ETag is the file hash when present; a row without one still needs a
                // stable value, so the public id is used rather than an empty string.
                etag: row.file_hash.clone().unwrap_or_else(|| row.public_id.clone()),
                last_modified: crate::support::time::to_utc_or_now(row.created_at),
                mime_type: row.mime_type,
            })
        })
        .collect();

    Ok(fold_listing(candidates, prefix, delimiter, after, limit))
}

/// Folds fetched rows into the entries one response carries.
///
/// An entry is either an object or a common prefix, and `max-keys` counts entries — that is
/// the unit S3 documents. Counting only objects was wrong in both directions: a page whose
/// extra row folded into a new prefix reported `IsTruncated=false` while unread keys
/// remained, so a client stopped early and never saw them; and a bucket of grouped folders
/// returned every prefix in one page no matter what `max-keys` said.
fn fold_listing(
    rows: Vec<ListingRow>,
    prefix: &str,
    delimiter: Option<&str>,
    after: Option<&str>,
    limit: i64,
) -> ListingRows {
    let fetched = rows.len();
    let mut objects: Vec<ListingRow> = Vec::new();
    let mut prefixes: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut next_marker: Option<String> = None;

    // `max-keys=0` asks for no entries, and there is no key a page of nothing could resume
    // after. S3 answers with an empty, complete result, not a truncated one.
    if limit <= 0 {
        return ListingRows {
            objects,
            prefixes,
            is_truncated: false,
            next_marker: None,
        };
    }

    let budget = limit as usize;
    let delimiter = delimiter.filter(|delimiter| !delimiter.is_empty());

    // A marker resuming INSIDE a group means the previous page already reported that group
    // as a common prefix; it must not be reported a second time.
    let resumed_inside = after.filter(|marker| !marker.is_empty());

    let mut entries = 0usize;
    let mut consumed = 0usize;
    let mut is_truncated = false;

    for row in rows {
        let key = row.key.clone();

        // With a delimiter, a key whose remainder after the prefix contains the delimiter
        // belongs to a common prefix rather than to the listing itself.
        let common = delimiter.and_then(|delimiter| {
            let remainder = row.key.strip_prefix(prefix).unwrap_or(&row.key);
            remainder
                .find(delimiter)
                .map(|position| format!("{prefix}{}", &remainder[..position + delimiter.len()]))
        });

        // A row that continues a prefix already on this page costs no entry: the group was
        // counted once, when its first key was folded.
        let needs_entry = common.as_ref().is_none_or(|name| !seen.contains(name));

        if needs_entry && entries == budget {
            is_truncated = true;
            break;
        }

        match common {
            Some(name) => {
                if needs_entry {
                    seen.insert(name.clone());
                    // `starts_with` covers both a marker that IS the prefix and one that
                    // points at a key inside the group.
                    let already_reported = resumed_inside.is_some_and(|marker| marker.starts_with(&name));
                    if !already_reported {
                        prefixes.push(name);
                        entries += 1;
                    }
                }
            }
            None => {
                objects.push(row);
                entries += 1;
            }
        }

        consumed += 1;
        next_marker = Some(key);
    }

    // Every fetched row was consumed, and there are more rows than one page holds: whether
    // further keys exist cannot be known from here, so the only safe answer is "there may
    // be". A page that ran out of rows before the limit is complete.
    if !is_truncated && consumed == fetched && fetched as i64 > limit {
        is_truncated = true;
    }

    if !is_truncated {
        next_marker = None;
    }

    ListingRows {
        objects,
        prefixes,
        is_truncated,
        next_marker,
    }
}

/// `POST /{bucket}?delete` — batch delete.
async fn delete_objects(context: &S3Context, bucket: &str, body: &str) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;
    let (keys, quiet) = xml::parse_delete_objects_body(body);

    if keys.is_empty() {
        return Err(S3Error::malformed_xml(format!("/{bucket}")));
    }

    let mut deleted = Vec::new();
    let mut errors = Vec::new();

    for key in keys {
        match soft_delete_object(found.id, &key).await {
            Ok(()) => deleted.push(key),
            Err(message) => errors.push((key, "InternalError".to_owned(), message)),
        }
    }

    // `quiet` suppresses the per-key success entries, which a client doing a bulk purge asks
    // for to keep the response small.
    let deleted_entries = if quiet { Vec::new() } else { deleted };

    Ok(context.xml(StatusCode::OK, xml::delete_result_xml(&deleted_entries, &errors)))
}

/// Soft-deletes one object.
///
/// A delete of a key that does not exist succeeds: S3 is idempotent here, and a client
/// retrying a delete after a timeout must not see an error.
async fn soft_delete_object(bucket_id: Uuid, key: &str) -> Result<(), String> {
    update!(File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false)) {
        is_deleted: true,
    })
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// `GET /{bucket}/{key}` — reads an object.
///
/// The bytes come from `services::object`, so a range request and a whole-object request
/// share one reader.
async fn get_object(
    context: &S3Context,
    bucket: &str,
    key: &str,
    headers: &[(String, String)],
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;
    let file = find_object(found.id, key).await?;

    let parts = crate::services::object::object_parts(&file)
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}/{key}")))?;

    if parts.is_empty() {
        return Err(S3Error::internal(
            "The object has no stored parts.",
            format!("/{bucket}/{key}"),
        ));
    }

    let etag = file.file_hash.clone().unwrap_or_else(|| file.public_id.clone());
    let range_header = header(headers, "range");

    crate::services::object::serve_object(context, bucket, key, &file, &parts, range_header, &etag)
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}/{key}")))
}

/// `HEAD /{bucket}/{key}` — the object's metadata without its body.
async fn head_object(context: &S3Context, bucket: &str, key: &str) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;
    let file = find_object(found.id, key).await?;

    let etag = file.file_hash.clone().unwrap_or_else(|| file.public_id.clone());

    let mut response = Response::new((StatusCode::OK, ""));
    for (name, value) in s3_headers::base_headers(&context.request_id) {
        response = response.with_header(name, value);
    }

    Ok(response
        .with_header("content-type", file.mime_type.clone())
        .with_header("content-length", file.size_bytes.to_string())
        .with_header("etag", format!("\"{etag}\""))
        .with_header("accept-ranges", "bytes")
        .with_header("last-modified", httpdate_now(&file)))
}

/// The `Last-Modified` value, falling back to now for a row with no timestamp.
fn httpdate_now(file: &File) -> String {
    crate::support::time::to_utc_or_now(file.created_at)
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

/// `PUT /{bucket}/{key}` — writes an object.
async fn put_object(
    context: &S3Context,
    request: Request,
    bucket: &str,
    key: &str,
    headers: &[(String, String)],
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    // A copy request carries its source in a header and no body.
    if let Some(source) = header(headers, "x-amz-copy-source") {
        return copy_object(context, found.id, key, source).await;
    }

    let resource = format!("/{bucket}/{key}");
    let body = crate::http::body::read_body_bytes(request)
        .await
        .map_err(|e| S3Error::invalid_argument(format!("cannot read the request body: {e}"), resource.clone()))?;

    verify_body(&body, headers, &resource)?;

    // A clone shares the buffer rather than copying it, so this keeps the fallback cheap:
    // the body moves into `write_object`, and the hash is only computed if that row somehow
    // has none.
    let etag_source = body.clone();

    let content_type = header(headers, "content-type")
        .unwrap_or("application/octet-stream")
        .to_owned();

    let file = crate::services::object::write_object(
        &context.pool,
        context.organization_id,
        found.id,
        key,
        body,
        &content_type,
    )
    .await
    .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}/{key}")))?;

    let etag = file
        .file_hash
        .clone()
        .unwrap_or_else(|| crate::support::crypto::sha256_hex(&etag_source));

    let mut response = Response::new((StatusCode::OK, ""));
    for (name, value) in s3_headers::base_headers(&context.request_id) {
        response = response.with_header(name, value);
    }
    Ok(response.with_header("etag", format!("\"{etag}\"")))
}

/// `PUT /{bucket}/{key}` with `x-amz-copy-source` — copies an object.
async fn copy_object(context: &S3Context, bucket_id: Uuid, key: &str, source: &str) -> Result<Response, S3Error> {
    // The source is `/<bucket>/<key>`, percent-encoded, optionally with a version id.
    let decoded = crate::support::s3_signing::decode_uri_component_safe(source.trim_start_matches('/'))
        .ok_or_else(|| S3Error::invalid_argument("x-amz-copy-source is not a valid URI", format!("/{key}")))?;

    // A version id would follow a `?`, which no version of this service has produced.
    let without_version = decoded.split('?').next().unwrap_or(&decoded);

    let (source_bucket, source_key) = without_version.split_once('/').ok_or_else(|| {
        S3Error::invalid_argument("x-amz-copy-source must name a bucket and a key", format!("/{key}"))
    })?;

    let found = find_bucket(context.organization_id, source_bucket).await?;
    let file = find_object(found.id, source_key).await?;

    crate::services::object::copy_object(bucket_id, key, &file)
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{key}")))?;

    let etag = file.file_hash.clone().unwrap_or_else(|| file.public_id.clone());

    Ok(context.xml(StatusCode::OK, xml::copy_object_result_xml(&etag, chrono::Utc::now())))
}

/// `DELETE /{bucket}/{key}` — removes an object.
async fn delete_object(context: &S3Context, bucket: &str, key: &str) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    soft_delete_object(found.id, key)
        .await
        .map_err(|e| S3Error::internal(e, format!("/{bucket}/{key}")))?;

    Ok(context.empty(StatusCode::NO_CONTENT))
}

/// Loads an object, refusing a soft-deleted one.
async fn find_object(bucket_id: Uuid, key: &str) -> Result<File, S3Error> {
    File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false))
        .first()
        .await
        .ok()
        .flatten()
        .ok_or_else(|| S3Error::no_such_key(key, format!("/{key}")))
}

/// `POST /{bucket}/{key}?uploads` — starts a multipart upload.
async fn create_multipart_upload(
    context: &S3Context,
    bucket: &str,
    key: &str,
    headers: &[(String, String)],
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    let upload_id = crate::support::crypto::random_token(24);
    let content_type = header(headers, "content-type");

    create!(MultipartUpload {
        upload_id: &upload_id,
        bucket_id: found.id,
        s3_key: key,
        status: STATUS_IN_PROGRESS,
        content_type: content_type,
    })
    .await
    .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}/{key}")))?;

    Ok(context.xml(
        StatusCode::OK,
        xml::initiate_multipart_upload_xml(bucket, key, &upload_id),
    ))
}

/// `PUT /{bucket}/{key}?uploadId=…&partNumber=…` — uploads one part.
async fn upload_part(
    context: &S3Context,
    request: Request,
    bucket: &str,
    key: &str,
    upload_id: &str,
    query: &[(String, String)],
    headers: &[(String, String)],
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    let part_number: i32 = param(query, "partNumber")
        .and_then(|v| v.parse().ok())
        .filter(|n| (1..=10_000).contains(n))
        .ok_or_else(|| {
            S3Error::invalid_argument(
                "partNumber must be an integer between 1 and 10000",
                format!("/{bucket}/{key}"),
            )
        })?;

    let upload = find_open_upload(found.id, key, upload_id).await?;

    let resource = format!("/{bucket}/{key}");
    let body = crate::http::body::read_body_bytes(request)
        .await
        .map_err(|e| S3Error::invalid_argument(format!("cannot read the part body: {e}"), resource.clone()))?;

    verify_body(&body, headers, &resource)?;

    let etag = crate::services::object::store_part(&context.pool, &upload.upload_id, part_number, body)
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}/{key}")))?;

    let mut response = Response::new((StatusCode::OK, ""));
    for (name, value) in s3_headers::base_headers(&context.request_id) {
        response = response.with_header(name, value);
    }
    Ok(response.with_header("etag", format!("\"{etag}\"")))
}

/// Loads an in-progress upload, refusing an unknown or finished one.
async fn find_open_upload(bucket_id: Uuid, key: &str, upload_id: &str) -> Result<MultipartUpload, S3Error> {
    let upload = MultipartUpload::query()
        .filter(MultipartUpload::upload_id.eq(upload_id))
        .filter(MultipartUpload::bucket_id.eq(bucket_id))
        .filter(MultipartUpload::s3_key.eq(key))
        .first()
        .await
        .ok()
        .flatten()
        .ok_or_else(|| S3Error::no_such_upload(upload_id, format!("/{key}")))?;

    if !upload.is_open() {
        return Err(S3Error::no_such_upload(upload_id, format!("/{key}")));
    }

    Ok(upload)
}

/// `POST /{bucket}/{key}?uploadId=…` — assembles the parts into an object.
async fn complete_multipart_upload(
    context: &S3Context,
    bucket: &str,
    key: &str,
    upload_id: &str,
    body: &str,
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;
    let upload = find_open_upload(found.id, key, upload_id).await?;

    let requested: Vec<CompletePart> = xml::parse_complete_multipart_body(body);
    if requested.is_empty() {
        return Err(S3Error::malformed_xml(format!("/{bucket}/{key}")));
    }

    let etag = crate::services::object::complete_multipart(&context.pool, &upload, &requested, key)
        .await
        .map_err(|e| match e {
            crate::services::object::ObjectError::InvalidPart(message) => {
                S3Error::invalid_part(message, format!("/{bucket}/{key}"))
            }
            other => S3Error::internal(other.to_string(), format!("/{bucket}/{key}")),
        })?;

    let location = format!("/{bucket}/{key}");
    Ok(context.xml(
        StatusCode::OK,
        xml::complete_multipart_upload_xml(bucket, key, &etag, &location),
    ))
}

/// `DELETE /{bucket}/{key}?uploadId=…` — abandons a multipart upload.
async fn abort_multipart_upload(
    context: &S3Context,
    bucket: &str,
    key: &str,
    upload_id: &str,
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    crate::services::object::abort_multipart(&context.pool, found.id, key, upload_id)
        .await
        .map_err(|error| match error {
            crate::services::object::ObjectError::InvalidPart(_) => {
                S3Error::no_such_upload(upload_id, format!("/{bucket}/{key}"))
            }
            other => S3Error::internal(other.to_string(), format!("/{bucket}/{key}")),
        })?;

    Ok(context.empty(StatusCode::NO_CONTENT))
}

/// `GET /{bucket}/{key}?uploadId=…` — the parts received so far.
async fn list_parts(
    context: &S3Context,
    bucket: &str,
    key: &str,
    upload_id: &str,
    query: &[(String, String)],
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    // A finished upload has no parts, and `list_parts` on one is a `NoSuchUpload` in S3.
    let upload = MultipartUpload::query()
        .filter(MultipartUpload::upload_id.eq(upload_id))
        .filter(MultipartUpload::bucket_id.eq(found.id))
        .filter(MultipartUpload::s3_key.eq(key))
        .first()
        .await
        .ok()
        .flatten()
        .ok_or_else(|| S3Error::no_such_upload(upload_id, format!("/{bucket}/{key}")))?;

    if !upload.is_open() {
        return Err(S3Error::no_such_upload(upload_id, format!("/{bucket}/{key}")));
    }

    let max_parts: u64 = param(query, "max-parts")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .map(|v| v.min(1000))
        .unwrap_or(1000);

    // `part-number-marker` is the part the client asked to resume AFTER; a missing parameter
    // and an explicit `0` both mean "from the first part".
    let part_number_marker: i32 = param(query, "part-number-marker")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|v| *v >= 0)
        .unwrap_or(0);

    // Fetch one extra part: a page holding exactly `max-parts` parts cannot show whether
    // more follow, and this endpoint used to answer `IsTruncated=false` unconditionally —
    // a client that re-listed after uploading more than `max-parts` parts assembled a
    // partial object out of the parts it was told were all of them.
    let mut parts = MultipartPart::query()
        .filter(MultipartPart::upload_id.eq(upload_id))
        .filter(MultipartPart::part_number.gt(part_number_marker))
        .order_by(MultipartPart::part_number.asc())
        .limit(max_parts + 1)
        .get()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}/{key}")))?;

    let is_truncated = parts.len() as u64 > max_parts;
    parts.truncate(max_parts as usize);

    let listed: Vec<ListedPart> = parts
        .into_iter()
        .map(|part| ListedPart {
            part_number: part.part_number,
            etag: part.etag,
            size_bytes: part.size_bytes,
            created_at: crate::support::time::to_utc_or_now(part.created_at),
        })
        .collect();

    Ok(context.xml(
        StatusCode::OK,
        xml::list_parts_xml(
            bucket,
            key,
            upload_id,
            &listed,
            part_number_marker as i64,
            max_parts as i64,
            is_truncated,
        ),
    ))
}

/// `GET /{bucket}?uploads` — the uploads in progress.
async fn list_multipart_uploads(
    context: &S3Context,
    bucket: &str,
    query: &[(String, String)],
) -> Result<Response, S3Error> {
    let found = find_bucket(context.organization_id, bucket).await?;

    let max_uploads: u64 = param(query, "max-uploads")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .map(|v| v.min(1000))
        .unwrap_or(1000);

    // Uploads are listed in key order — the order S3 documents and the only one a
    // `key-marker` can resume. Ordering by initiation time made the marker meaningless: a
    // second page re-read the first one and never advanced.
    let key_marker = param(query, "key-marker").filter(|v| !v.is_empty());
    // A key alone cannot resume inside a group of uploads that share it, so the id comes with
    // it. An id without a key is meaningless and is ignored, as S3 documents.
    let upload_id_marker = param(query, "upload-id-marker")
        .filter(|v| !v.is_empty())
        .filter(|_| key_marker.is_some());

    let mut builder = MultipartUpload::query()
        .filter(MultipartUpload::bucket_id.eq(found.id))
        .filter(MultipartUpload::status.eq(STATUS_IN_PROGRESS));

    if let Some(marker) = key_marker {
        // Without an upload-id-marker S3 includes only keys strictly greater than the marker;
        // with one, the pair decides — a key-only filter would hand back the upload the
        // previous page ended on, and `gt` on the key alone would skip its siblings.
        builder = match upload_id_marker {
            Some(marker_id) => builder.filter(laravel::db::any([
                MultipartUpload::s3_key.gt(marker),
                laravel::db::all([
                    MultipartUpload::s3_key.eq(marker),
                    MultipartUpload::upload_id.gt(marker_id),
                ]),
            ])),
            None => builder.filter(MultipartUpload::s3_key.gt(marker)),
        };
    }

    // One extra upload, because a full page cannot show whether more follow.
    let mut uploads = builder
        .order_by(MultipartUpload::s3_key.asc())
        .order_by(MultipartUpload::upload_id.asc())
        .limit(max_uploads + 1)
        .get()
        .await
        .map_err(|e| S3Error::internal(e.to_string(), format!("/{bucket}")))?;

    let is_truncated = uploads.len() as u64 > max_uploads;
    uploads.truncate(max_uploads as usize);

    let listed: Vec<ListedUpload<'_>> = uploads
        .iter()
        .map(|upload| ListedUpload {
            key: &upload.s3_key,
            upload_id: &upload.upload_id,
            initiated_at: crate::support::time::to_utc_or_now(upload.initiated_at),
            initiated_by: upload.initiated_by.as_deref().unwrap_or(""),
        })
        .collect();

    Ok(context.xml(
        StatusCode::OK,
        xml::list_multipart_uploads_xml(
            bucket,
            &listed,
            max_uploads as i64,
            is_truncated,
            key_marker,
            upload_id_marker,
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_bucket_names_pass() {
        assert!(validate_bucket_name("assets").is_ok());
        assert!(validate_bucket_name("my-bucket-2024").is_ok());
        assert!(validate_bucket_name("a.b.c").is_ok());
    }

    #[test]
    fn too_short_or_too_long_is_refused() {
        assert!(validate_bucket_name("ab").is_err());
        assert!(validate_bucket_name(&"a".repeat(64)).is_err());
    }

    #[test]
    fn uppercase_and_underscore_are_refused() {
        assert!(validate_bucket_name("Assets").is_err());
        assert!(validate_bucket_name("my_bucket").is_err());
    }

    #[test]
    fn leading_or_trailing_separators_are_refused() {
        assert!(validate_bucket_name("-bucket").is_err());
        assert!(validate_bucket_name("bucket-").is_err());
        assert!(validate_bucket_name(".bucket").is_err());
        assert!(validate_bucket_name("bucket.").is_err());
    }

    #[test]
    fn reserved_names_are_refused() {
        assert!(validate_bucket_name("xn--abc").is_err());
        assert!(validate_bucket_name("bucket-s3alias").is_err());
    }

    #[test]
    fn adjacent_dot_and_hyphen_is_refused() {
        assert!(validate_bucket_name("a.-b").is_err());
        assert!(validate_bucket_name("a-.b").is_err());
    }

    #[test]
    fn an_ip_shaped_name_is_refused() {
        assert!(validate_bucket_name("192.168.1.1").is_err());
    }

    #[test]
    fn max_keys_defaults_and_clamps() {
        assert_eq!(max_keys(&[]), 1000);
        assert_eq!(max_keys(&[("max-keys".to_owned(), "10".to_owned())]), 10);
        assert_eq!(max_keys(&[("max-keys".to_owned(), "99999".to_owned())]), 1000);
        assert_eq!(max_keys(&[("max-keys".to_owned(), "0".to_owned())]), 0);
        assert_eq!(max_keys(&[("max-keys".to_owned(), "junk".to_owned())]), 1000);
    }

    #[test]
    fn encoding_type_accepts_only_url() {
        assert_eq!(
            encoding_type(&[("encoding-type".to_owned(), "url".to_owned())]),
            Some("url")
        );
        assert_eq!(
            encoding_type(&[("encoding-type".to_owned(), "base64".to_owned())]),
            None
        );
    }

    /// Builds one fetched row for the listing fold.
    fn row(key: &str) -> ListingRow {
        ListingRow {
            key: key.to_owned(),
            size_bytes: key.len() as i64,
            etag: format!("etag-{key}"),
            last_modified: chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0)
                .expect("the epoch is a valid timestamp"),
            mime_type: "application/octet-stream".to_owned(),
        }
    }

    /// `max-keys` counts entries, and a common prefix is one entry.
    ///
    /// Counting only objects meant a page whose keys ALL folded into prefixes reported
    /// `IsTruncated=false`: a bucket of a hundred folders answered two of them and claimed
    /// that was everything, so a client never saw the other ninety-eight.
    #[test]
    fn max_keys_counts_common_prefixes() {
        let listing = fold_listing(vec![row("a/1"), row("a/2"), row("b/1")], "", Some("/"), None, 1);

        assert_eq!(listing.prefixes, vec!["a/".to_owned()]);
        assert!(listing.objects.is_empty());
        assert!(
            listing.is_truncated,
            "keys it never reported must not be called complete"
        );
        // The second key of an already-counted group costs no entry, so the marker advances
        // past it rather than pointing back at the group's first key.
        assert_eq!(listing.next_marker.as_deref(), Some("a/2"));
    }

    /// A page that stops before the extra row is complete, and carries no token.
    #[test]
    fn a_page_that_ran_out_of_rows_is_complete() {
        let listing = fold_listing(vec![row("a.txt"), row("b.txt")], "", None, None, 5);

        assert_eq!(listing.objects.len(), 2);
        assert!(!listing.is_truncated);
        assert_eq!(listing.next_marker, None);
    }

    /// The extra row means "there may be more", not "here it is".
    #[test]
    fn the_extra_row_is_not_returned_and_marks_truncation() {
        let listing = fold_listing(vec![row("a.txt"), row("b.txt"), row("c.txt")], "", None, None, 2);

        assert_eq!(
            listing.objects.iter().map(|o| o.key.as_str()).collect::<Vec<_>>(),
            vec!["a.txt", "b.txt"],
            "a page never carries more entries than max-keys"
        );
        assert!(listing.is_truncated);
        assert_eq!(listing.next_marker.as_deref(), Some("b.txt"));
    }

    /// Resuming inside a group does not re-report the prefix the previous page carried.
    #[test]
    fn resuming_inside_a_group_does_not_repeat_its_prefix() {
        let listing = fold_listing(vec![row("dir/2"), row("dir/3")], "", Some("/"), Some("dir/1"), 10);

        assert!(listing.prefixes.is_empty());
        assert!(listing.objects.is_empty());
        assert!(!listing.is_truncated);
    }

    /// A nested key folds into the prefix up to the first delimiter only.
    #[test]
    fn a_prefix_stops_at_the_first_delimiter() {
        let listing = fold_listing(vec![row("a/b/c.txt")], "", Some("/"), None, 10);

        assert_eq!(listing.prefixes, vec!["a/".to_owned()]);
        assert!(listing.objects.is_empty());
    }

    /// A prefix filter is applied to the folded remainder, not to the whole key.
    #[test]
    fn a_prefix_filter_strips_itself_before_folding() {
        let listing = fold_listing(vec![row("logs/2024/01.txt")], "logs/", Some("/"), None, 10);

        assert_eq!(listing.prefixes, vec!["logs/2024/".to_owned()]);
    }

    /// `max-keys=0` asks for nothing and says so without a token it cannot honour.
    #[test]
    fn zero_max_keys_is_an_empty_complete_page() {
        let listing = fold_listing(vec![row("a.txt")], "", None, None, 0);

        assert!(listing.objects.is_empty());
        assert!(!listing.is_truncated);
        assert_eq!(listing.next_marker, None);
    }

    /// A body that does not hash to the signed value is refused, not stored.
    ///
    /// The signature proves who sent the headers; this is what proves the bytes are the ones
    /// that were signed. It was never called, so a corrupted PUT was stored and answered 200.
    #[test]
    fn a_body_that_does_not_match_the_signed_hash_is_refused() {
        use sha2::Digest;

        let body = b"hello world";
        let signed = || {
            vec![(
                "x-amz-content-sha256".to_owned(),
                hex::encode(sha2::Sha256::digest(body)),
            )]
        };

        assert!(verify_body(body, &signed(), "/b/k").is_ok());

        let wrong = [("x-amz-content-sha256".to_owned(), "deadbeef".to_owned())];
        let error = verify_body(body, &wrong, "/b/k").expect_err("a mismatch must be refused");
        assert_eq!(error.code, "BadDigest");
        assert_eq!(error.status, axum::http::StatusCode::BAD_REQUEST);

        // A presigned PUT signs UNSIGNED-PAYLOAD and claims no hash to compare.
        let unsigned = [("x-amz-content-sha256".to_owned(), "UNSIGNED-PAYLOAD".to_owned())];
        assert!(verify_body(body, &unsigned, "/b/k").is_ok());

        // A request with no hash header at all is not this check's business.
        assert!(verify_body(body, &[], "/b/k").is_ok());
    }
}
